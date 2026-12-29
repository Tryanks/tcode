use super::*;
use crate::app::control::tests::{indexed_host, said, turn_completed};
use crate::app::next_command;
use crate::app::test_support::*;
use agent::ItemStatus;
use agent::test_support::{ev, item};
use control_mcp::{ControlOp, GetThreadParams, MoveThreadParams, SetTitleParams, Workspace};
use serde_json::json;
use tcode_protocol::{QueuedPending, TurnDue, test_support::cmd};

const MESSAGE: &str = "Find out why the sync test flakes";

fn stored_project(store: &TestStore, id: &str, root: &Path, edit: impl FnOnce(&mut Project)) {
    std::fs::create_dir_all(root).unwrap();
    let mut project = Project::from_root(root.to_path_buf());
    project.id = id.into();
    edit(&mut project);
    store.upsert_project(&project).unwrap();
}

fn start_with(project_id: &str, edit: impl FnOnce(&mut StartThreadParams)) -> ControlOp {
    let mut params = StartThreadParams {
        project_id: Some(project_id.into()),
        cwd: None,
        workspace: None,
        subagent: None,
        provider: Some("codex".into()),
        collaboration: None,
        acp_agent: None,
        model: None,
        profile: None,
        options: None,
        title: Some("Investigate the flaky test".into()),
        message: MESSAGE.into(),
        notify: None,
        attachments: None,
        request_id: "start-1".into(),
    };
    edit(&mut params);
    ControlOp::StartThread(params)
}

fn started(cx: &TestAppContext) -> Vec<SessionMeta> {
    cx.seen()
        .sessions()
        .filter(|m| m.started_by.is_some())
        .cloned()
        .collect()
}

fn permission(meta: &SessionMeta) -> Option<&serde_json::Value> {
    meta.option_selections
        .iter()
        .find(|s| s.id == "permissions")
        .map(|s| &s.value)
}

fn host_with_caller(
    store: &TestStore,
    cx: &mut TestAppContext,
) -> (PathBuf, TestEntity, Providers) {
    let root = store.root().join("project");
    stored_project(store, "a", &root, |_| {});
    store.thread_in("caller", ProviderKind::ClaudeCode, "a", &root, |_| {});
    let (state, providers) = indexed_host(cx, store);
    (root, state, providers)
}

#[test]
fn a_started_thread_keeps_a_given_title_and_leaves_its_starter_free_to_rename_itself() {
    let store = TestStore::new("tcode-control-started-title");
    let cx = &mut TestAppContext::default();
    let (_, state, providers) = host_with_caller(&store, cx);
    state.patch(cx, SettingsPatch::AgentTitles(true));
    let titled = state
        .control_op(cx, "caller", start_with("a", |_| {}))
        .unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let untitled = state
        .control_op(
            cx,
            "caller",
            start_with("a", |p| {
                p.title = None;
                p.subagent = Some(true);
                p.request_id = "start-2".into();
            }),
        )
        .unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let set_title = || {
        ControlOp::SetTitle(SetTitleParams {
            title: "Flaky login test".into(),
        })
    };

    assert!(state.control_op(cx, &titled, set_title()).is_err());
    assert_eq!(
        state.control_op(cx, &untitled, set_title()),
        Ok(json!({"title": "Flaky login test"}))
    );

    providers.started(cx, 1).play([ev::started(item::subagent(
        "task",
        None,
        "general",
        "Inspect routing",
        ItemStatus::InProgress,
    ))]);
    cx.run_until_seen(|view| view.mirror("task").is_some());
    assert_eq!(
        state.control_op(cx, "caller", set_title()),
        Ok(json!({"title": "Flaky login test"}))
    );
}

#[test]
fn start_thread_makes_one_ordinary_thread_across_retries_and_restarts() {
    let store = TestStore::new("tcode-control-start-thread");
    let root = store.root().join("project");
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("notes.txt"), b"notes").unwrap();
    stored_project(&store, "a", &root, |p| {
        p.permission_defaults
            .insert("codex".into(), "read_only".into());
    });
    store.thread_in("caller", ProviderKind::ClaudeCode, "a", &root, |_| {});
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    state.open(cx, "caller");
    let draft = crate::app::extract!(
        state.cmd_ok(cx, cmd::start_draft("a", root.clone())),
        CommandResponse::SessionId(Some(draft)) => draft
    );
    state.open(cx, &draft);

    let shot = cx.seen().status("caller").attachments_dir.join("shot.png");
    std::fs::create_dir_all(shot.parent().unwrap()).unwrap();
    std::fs::write(&shot, b"png").unwrap();
    let outside = std::env::temp_dir().display().to_string();
    let notes = root.join("notes.txt").display().to_string();
    let perms = [("permissions".to_owned(), json!("full_access"))]
        .into_iter()
        .collect();
    for op in [
        start_with("a", |p| p.options = Some(perms)),
        start_with("a", |p| p.cwd = Some("../".into())),
        start_with("a", |p| p.cwd = Some(outside)),
        start_with("a", |p| p.attachments = Some(vec![notes])),
    ] {
        assert!(state.control_op(cx, "caller", op).is_err());
    }
    cx.run_until_parked();
    assert!(started(cx).is_empty());

    providers.hold();
    let first = state
        .control_op(
            cx,
            "caller",
            start_with("a", |p| {
                p.cwd = Some("sub".into());
                p.attachments = Some(vec![shot.display().to_string()]);
            }),
        )
        .unwrap();
    assert_eq!((first.get("created"), first.get("title")), (None, None));
    let id = first["thread_id"].as_str().unwrap().to_owned();
    state.open(cx, &id);
    let threads = started(cx);
    assert_eq!(threads.len(), 1);
    let meta = &threads[0];
    assert_eq!(meta.id, id);
    assert_eq!(meta.parent_session_id, None);
    assert_eq!(meta.title, "Investigate the flaky test");
    assert_eq!(meta.cwd, root.join("sub"));
    assert_eq!(permission(meta), Some(&json!("read_only")));
    let status = cx.seen().status(&id);
    assert!(!status.draft);
    assert_eq!(status.queued_messages[0].text, MESSAGE);
    let standing = cx.seen().status(&draft);
    assert!(standing.draft, "the user's draft stays a draft");
    assert!(standing.queued_messages.is_empty());

    let retry = state
        .control_op(cx, "caller", start_with("a", |_| {}))
        .unwrap();
    assert_eq!(retry["created"], false);
    assert_eq!(retry["thread_id"], id.as_str());
    cx.run_until_parked();
    assert_eq!(started(cx).len(), 1);

    providers.let_go();
    let provider = providers.started(cx, 0);
    let (delivery_id, text, attachments) = crate::app::extract!(
        provider.next_command(cx),
        SessionCommand::SendTurn { delivery_id, text, attachments, .. } => (delivery_id, text, attachments)
    );
    assert_eq!(text, MESSAGE);
    assert_eq!(attachments.len(), 1);
    provider.play([AgentEvent::TurnAccepted { delivery_id }]);
    provider.fence(cx, &id);
    assert_eq!(said(cx, &id, MessageOrigin::Agent), [MESSAGE]);
    cx.run_until_parked();
    drop(state);

    let cx = &mut TestAppContext::default();
    let (restarted, _providers) = played_host(cx, &store);
    restarted.subscribe(cx, Topic::Index);
    let after = restarted
        .control_op(cx, "caller", start_with("a", |_| {}))
        .unwrap();
    assert_eq!(after["created"], false);
    assert_eq!(after["thread_id"], id.as_str());
    cx.run_until_parked();
    assert_eq!(started(cx).len(), 1);

    // An untitled started thread gets its title from its first message.
    let answer = restarted
        .control_op(
            cx,
            "caller",
            start_with("a", |p| {
                p.request_id = "untitled-1".into();
                p.title = None;
            }),
        )
        .unwrap();
    let untitled = answer["thread_id"].as_str().unwrap().to_owned();
    assert_eq!(
        answer["title"].as_str(),
        Some(cx.seen().session(&untitled).unwrap().title.as_str())
    );
    let provider = _providers.started(cx, 0);
    let (delivery_id, _) = provider.next_turn(cx);
    provider.play([AgentEvent::TurnAccepted { delivery_id }]);
    cx.run_until_seen(|v| {
        v.session(&untitled)
            .is_some_and(|m| !m.title.starts_with("New "))
    });
    assert_eq!(cx.seen().session(&untitled).unwrap().title, MESSAGE);
}

#[test]
fn a_subagent_is_a_child_that_owes_its_caller_a_report() {
    use tcode_core::settings::ChildApprovalMode;
    use tcode_core::settlement::AgentReport;

    let store = TestStore::new("tcode-control-start-subagent");
    let root = store.root().join("project");
    stored_project(&store, "a", &root, |p| {
        p.permission_defaults
            .insert("codex".into(), "read_only".into());
    });
    let cwd = root.join("sub");
    store.thread_in("caller", ProviderKind::ClaudeCode, "a", &cwd, |_| {});
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    let sub = |req: &str, f: &dyn Fn(&mut StartThreadParams)| {
        start_with("a", |p| {
            p.request_id = req.into();
            p.subagent = Some(true);
            f(p);
        })
    };

    let ordinary_wt = start_with("a", |p| {
        p.request_id = "ordinary-worktree".into();
        p.workspace = Some(Workspace::Worktree);
    });
    assert!(state.control_op(cx, "caller", ordinary_wt).is_err());

    state.patch(cx, SettingsPatch::OrchestrateChildWorktrees(false));
    for (n, (mode, permitted)) in [
        (ChildApprovalMode::Orchestrator, "ask"),
        (ChildApprovalMode::Auto, "auto_review"),
        (ChildApprovalMode::AlwaysAllow, "full_access"),
        (ChildApprovalMode::Manual, "ask"),
    ]
    .into_iter()
    .enumerate()
    {
        state.patch(cx, SettingsPatch::OrchestrateChildApproval(mode));
        let reply = state
            .control_op(cx, "caller", sub(&format!("child-{n}"), &|_| {}))
            .unwrap();
        let id = reply["thread_id"].as_str().unwrap().to_owned();
        let (_, message) = providers.started(cx, n).next_turn(cx);
        assert!(message.starts_with(MESSAGE));
        assert!(message.ends_with(tcode_core::notice::CHILD_REPORT_FOOTER));
        let meta = cx.seen().session(&id).unwrap();
        assert_eq!(meta.parent_session_id.as_deref(), Some("caller"));
        assert_eq!(meta.cwd, cwd);
        assert_eq!(meta.report(), AgentReport::Expected);
        assert_eq!(permission(meta), Some(&json!(permitted)), "{mode:?}");
    }

    let before = started(cx).len();
    state.patch(cx, SettingsPatch::OrchestrateChildWorktrees(true));
    let isolated = sub("isolated", &|p| p.cwd = Some(".".into()));
    assert!(state.control_op(cx, "caller", isolated).is_err());
    cx.run_until_parked();
    assert_eq!(started(cx).len(), before);
}

#[test]
fn a_brief_names_who_sent_it_and_the_sender_hears_it_was_taken() {
    use tcode_core::control::action;
    use tcode_core::session::DeliveryHow;
    let store = TestStore::new("tcode-control-brief-sender");
    let root = store.root().join("project");
    stored_project(&store, "a", &root, |_| {});
    store.thread_in("caller", ProviderKind::ClaudeCode, "a", &root, |_| {});
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &store);
    state.open(cx, "caller");
    let reply = state
        .control_op(cx, "caller", start_with("a", |_| {}))
        .unwrap();
    let id = reply["thread_id"].as_str().unwrap().to_owned();
    state.open(cx, &id);
    let child = providers.started(cx, 0);
    let (delivery_id, _) = child.next_turn(cx);
    child.play([AgentEvent::TurnAccepted { delivery_id }]);
    child.fence(cx, &id);
    cx.run_until_seen(|view| !view.records("caller").is_empty());

    let records = cx.seen().records(&id);
    let sent = records
        .iter()
        .find_map(|record| match &record.event {
            AgentEvent::ControlAction(sent) if sent.action == action::START_THREAD => {
                sent.message_id.clone()
            }
            _ => None,
        })
        .unwrap();
    let brief = records
        .iter()
        .find(|record| record.delivery.is_some())
        .unwrap();
    let written = Some((brief.sender.clone(), brief.delivery.clone()));
    assert_eq!(
        (
            brief
                .sender
                .as_ref()
                .map(|sender| sender.thread_id.as_str()),
            brief.delivery.as_ref().map(|delivery| delivery.how),
            brief
                .delivery
                .as_ref()
                .and_then(|delivery| delivery.message_id.as_deref()),
        ),
        (
            Some("caller"),
            Some(DeliveryHow::Started),
            Some(sent.as_str())
        )
    );
    let receipts: Vec<_> = cx
        .seen()
        .records("caller")
        .iter()
        .filter_map(|record| match &record.event {
            AgentEvent::ControlAction(receipt) => Some((
                receipt.actor_thread_id.clone(),
                receipt.action.clone(),
                receipt.message_id.clone(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        receipts,
        [(id.clone(), action::MESSAGE_DELIVERED.to_owned(), Some(sent))]
    );

    state.cmd_ok(cx, Command::ShutdownAllAndFlush);
    let cx = &mut TestAppContext::default();
    let (state, _providers) = played_host(cx, &store);
    state.open(cx, &id);
    let stored = |records: &[StoredEvent]| {
        records
            .iter()
            .find(|record| record.delivery.is_some())
            .map(|record| (record.sender.clone(), record.delivery.clone()))
    };
    assert_eq!(
        stored(cx.seen().records(&id)),
        written,
        "kept across a restart"
    );
}

fn acp_test_settings() -> Settings {
    let mut settings = Settings::default();
    let agent = |id: &str, name: &str, enabled: bool| InstalledAgent {
        id: id.into(),
        name: name.into(),
        version: String::new(),
        icon: None,
        launch: agent::AcpLaunch::Custom {
            command: id.into(),
            args: Vec::new(),
            env: Vec::new(),
        },
        enabled,
        env: Vec::new(),
        hidden_models: Vec::new(),
        launch_args: None,
    };
    for (id, name, enabled) in [
        ("custom:antigravity", "Antigravity", true),
        ("custom:disabled", "Disabled", false),
        ("cursor", "Cursor", true),
    ] {
        settings
            .acp_agents
            .insert(id.into(), agent(id, name, enabled));
    }
    settings.providers.entry("pi".into()).or_default().enabled = false;
    settings
}

#[test]
fn start_thread_validates_acp_agent_and_list_providers_filters_duplicates() {
    let store = TestStore::new("tcode-control-validate-acp");
    tcode_services::settings::SettingsStore::new(store.root().clone())
        .save(&acp_test_settings())
        .unwrap();
    let cx = &mut TestAppContext::default();
    let (_root, state, _providers) = host_with_caller(&store, cx);
    state.patch(cx, SettingsPatch::OrchestrateChildWorktrees(false));

    let listed = state
        .control_op(cx, "caller", ControlOp::ListProviders(Default::default()))
        .unwrap();
    let acp_row = listed["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "acp")
        .unwrap();
    let ids: Vec<_> = acp_row["acp_agents"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str())
        .collect();
    assert_eq!(ids, ["custom:antigravity"], "no native duplicate");
    let kinds: Vec<_> = listed["providers"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["kind"].as_str())
        .collect();
    assert!(
        kinds.contains(&"codex") && !kinds.contains(&"pi"),
        "{kinds:?}"
    );
    assert_eq!(listed["disabled"], json!(["pi", "Disabled"]));

    let sub = |req: &str, f: &dyn Fn(&mut StartThreadParams)| {
        start_with("a", |p| {
            p.request_id = req.into();
            p.subagent = Some(true);
            f(p);
        })
    };
    let acp_sub = |req: &str, agent: Option<&str>, f: &dyn Fn(&mut StartThreadParams)| {
        sub(req, &|p| {
            p.provider = Some("acp".into());
            p.acp_agent = agent.map(str::to_owned);
            f(p);
        })
    };

    for (label, op, reason) in [
        (
            "missing acp_agent",
            acp_sub("missing", None, &|_| {}),
            "acp_agent is required",
        ),
        (
            "unknown acp_agent",
            acp_sub("unknown", Some("custom:nope"), &|_| {}),
            "unknown acp_agent: custom:nope",
        ),
        (
            "disabled acp_agent",
            acp_sub("disabled", Some("custom:disabled"), &|_| {}),
            "acp_agent custom:disabled is disabled",
        ),
        (
            "native-duplicate acp_agent",
            acp_sub("duplicate", Some("cursor"), &|_| {}),
            "duplicates a native provider",
        ),
        (
            "acp_agent on native provider",
            sub("native-with-acp", &|p| {
                p.acp_agent = Some("custom:antigravity".into())
            }),
            "acp_agent is only valid when provider is acp",
        ),
        (
            "profile on acp",
            acp_sub("acp-profile", Some("custom:antigravity"), &|p| {
                p.profile = Some("custom-profile".into())
            }),
            "profile is not valid when provider is acp",
        ),
        (
            "model on acp",
            acp_sub("acp-model", Some("custom:antigravity"), &|p| {
                p.model = Some("gemini-4-neon".into())
            }),
            "acp:model",
        ),
        (
            "approval-governing option on acp",
            acp_sub("acp-mode", Some("custom:antigravity"), &|p| {
                p.options = Some(
                    [(agent::ACP_MODE_OPTION_ID.to_owned(), json!("auto"))]
                        .into_iter()
                        .collect(),
                );
            }),
            "sets the permission mode",
        ),
    ] {
        let err = state
            .control_op(cx, "caller", op)
            .expect_err(&format!("{label} must be refused"));
        assert!(
            err.contains(reason),
            "{label}: expected `{reason}`, got `{err}`"
        );
    }
    cx.run_until_parked();
    assert!(started(cx).is_empty());
}

#[test]
fn acp_subagent_without_attached_mcp_falls_back_without_a_reminder() {
    let store = TestStore::new("tcode-control-start-acp-fallback");
    tcode_services::settings::SettingsStore::new(store.root().clone())
        .save(&acp_test_settings())
        .unwrap();
    let cx = &mut TestAppContext::default();
    let (_root, state, providers) = host_with_caller(&store, cx);
    state.patch(cx, SettingsPatch::OrchestrateChildWorktrees(false));

    let op = start_with("a", |p| {
        p.request_id = "acp-subagent".into();
        p.subagent = Some(true);
        p.provider = Some("acp".into());
        p.acp_agent = Some("custom:antigravity".into());
        p.options = Some(
            [("acp:model".to_owned(), json!("gemini-4-neon"))]
                .into_iter()
                .collect(),
        );
    });
    let reply = state.control_op(cx, "caller", op).unwrap();
    let id = reply["thread_id"].as_str().unwrap().to_owned();
    state.subscribe(
        cx,
        Topic::SessionStatus {
            session_id: id.clone(),
        },
    );
    let meta = cx.seen().session(&id).unwrap().clone();
    assert_eq!(meta.provider, ProviderKind::Acp);
    assert_eq!(meta.acp_agent_id.as_deref(), Some("custom:antigravity"));
    assert_eq!(meta.model, None);
    assert!(
        meta.option_selections
            .iter()
            .any(|s| s.id == "acp:model" && s.value == json!("gemini-4-neon"))
    );
    assert_eq!(meta.parent_session_id.as_deref(), Some("caller"));

    let child = providers.started(cx, 0);
    let (delivery_id, text) = child.next_turn(cx);
    assert!(text.starts_with(MESSAGE));
    child.play([
        AgentEvent::McpServersNotAttached,
        AgentEvent::TurnAccepted { delivery_id },
        ev::assistant("a1", "ACP investigation complete"),
        turn_completed(),
    ]);

    let (_, callback) = providers.started(cx, 1).next_turn(cx);
    assert!(callback.contains(tcode_core::notice::ORCHESTRATE_FALLBACK_LABEL));
    assert!(callback.contains("ACP investigation complete"));
    cx.run_until_parked();
    assert!(
        next_command(&child.commands).is_err(),
        "no reminder when MCP unattached"
    );
    assert!(cx.seen().status(&id).queued_messages.is_empty());
    assert_eq!(
        cx.seen().session(&id).unwrap().report(),
        tcode_core::settlement::AgentReport::Unreported
    );
}

#[test]
fn send_message_delivers_now_unless_asked_and_says_how() {
    let store = TestStore::new("tcode-control-send");
    let root = store.root().clone();
    store.thread_in(
        "caller",
        ProviderKind::ClaudeCode,
        "p",
        &root.join("caller"),
        |_| {},
    );
    for id in ["settled", "running", "later"] {
        store.thread_in(id, ProviderKind::Codex, "p", &root.join(id), |m| {
            if id == "settled" {
                m.settled_at = Some(1);
            }
        });
    }
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    state.open(cx, "settled");
    state.open(cx, "later");
    let running = first_turn(&state, cx, &providers, "running", 0);
    providers.hold();
    let text = "Rebase on main when you can";
    let send = |ids: &[&str], mode: Option<SendMode>, attachments: Option<Vec<String>>| {
        ControlOp::SendMessage(SendMessageParams {
            thread_ids: ids.iter().map(|id| (*id).to_owned()).collect(),
            text: text.into(),
            mode,
            attachments,
            request_id: None,
        })
    };
    let last_human = |cx: &mut TestAppContext| {
        ["settled", "running", "later"].map(|id| {
            let op = ControlOp::GetThread(GetThreadParams {
                thread_id: id.into(),
            });
            state.control_op(cx, "caller", op).unwrap()["last_human_message_at"].clone()
        })
    };
    let before = last_human(cx);
    let at = cx.now_secs() + 3600;
    let hosts = send(
        &["later"],
        None,
        Some(vec![std::env::temp_dir().display().to_string()]),
    );
    assert!(state.control_op(cx, "caller", hosts).is_err());

    let now = state
        .control_op(cx, "caller", send(&["running", "settled"], None, None))
        .unwrap();
    let joining = state
        .control_op(cx, "caller", send(&["settled"], None, None))
        .unwrap();
    let queued = state
        .control_op(
            cx,
            "caller",
            send(&["running"], Some(SendMode::Queue), None),
        )
        .unwrap();
    let scheduled = state
        .control_op(
            cx,
            "caller",
            send(&["later"], Some(SendMode::Schedule { at }), None),
        )
        .unwrap();

    let how = |answer: &serde_json::Value, n: usize| {
        let result = &answer["results"][n];
        (result["delivery"].clone(), result["reason"].clone())
    };
    assert_eq!(
        [
            how(&now, 0),
            how(&now, 1),
            how(&joining, 0),
            how(&queued, 0),
            how(&scheduled, 0),
        ],
        [
            (json!("steering"), json!("steered")),
            (json!("starting"), json!("started")),
            (json!("joining"), json!("queued")),
            (json!("queued"), json!("queued")),
            (json!("scheduled"), json!("scheduled")),
        ]
    );
    assert!(now["results"][1]["side_effects"].is_array());
    assert_eq!(scheduled["results"][0]["due"], json!(at));

    assert_eq!(running.next_steer(cx), text);
    running.fence(cx, "running");
    assert_eq!(said(cx, "running", MessageOrigin::Agent), [text]);
    assert!(!cx.seen().session("settled").unwrap().is_settled());
    let waiting = |cx: &TestAppContext, id: &str| cx.seen().status(id).queued_messages.clone();
    assert_eq!(
        waiting(cx, "settled")
            .iter()
            .map(|m| m.pending)
            .collect::<Vec<_>>(),
        [None, Some(QueuedPending::Joining)]
    );
    assert_eq!(waiting(cx, "later")[0].fire_at_unix_secs, Some(at));
    assert_eq!(
        last_human(cx),
        before,
        "an agent's message is not the user's activity"
    );

    providers.let_go();
    let settled = providers.started_in(cx, &root.join("settled"));
    settled.start_turn(cx, "turn");
    assert_eq!(
        settled.next_steer(cx),
        text,
        "the message sent while the turn was starting joins it"
    );
    settled.fence(cx, "settled");
    assert_eq!(said(cx, "settled", MessageOrigin::Agent), [text, text]);
}

fn send_to(id: &str, mode: Option<SendMode>) -> ControlOp {
    ControlOp::SendMessage(SendMessageParams {
        thread_ids: vec![id.into()],
        text: format!("for {id}"),
        mode,
        attachments: None,
        request_id: None,
    })
}

#[test]
fn the_sender_hears_when_its_message_is_taken_or_dropped_and_keeps_no_copy() {
    use tcode_core::control::action;
    use tcode_core::session::DeliveryHow;
    let store = TestStore::new("tcode-control-receipts");
    let root = store.root().clone();
    store.thread_in(
        "caller",
        ProviderKind::ClaudeCode,
        "p",
        &root.join("caller"),
        |_| {},
    );
    for id in ["busy", "idle"] {
        store.thread_in(id, ProviderKind::Codex, "p", &root.join(id), |_| {});
    }
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &store);
    state.open(cx, "caller");
    let busy = first_turn(&state, cx, &providers, "busy", 0);
    state.open(cx, "idle");
    let sent = |cx: &mut TestAppContext, id: &str, mode| {
        let answer = state.control_op(cx, "caller", send_to(id, mode)).unwrap();
        answer["results"][0]["message_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let steered = sent(cx, "busy", None);
    let waiting = sent(cx, "busy", Some(SendMode::Queue));
    let started = sent(cx, "idle", None);
    let SessionCommand::Steer { request_id, .. } = busy.next_command(cx) else {
        panic!("the running turn is steered");
    };
    let idle = providers.started_in(cx, &root.join("idle"));
    let (delivery_id, _) = idle.next_turn(cx);
    busy.fence(cx, "busy");
    idle.fence(cx, "idle");
    let in_caller = |cx: &TestAppContext| {
        cx.seen()
            .records("caller")
            .iter()
            .filter_map(|record| match &record.event {
                AgentEvent::ControlAction(receipt) => Some((
                    receipt.actor_thread_id.clone(),
                    receipt.action.clone(),
                    receipt.message_id.clone().unwrap_or_default(),
                    receipt.delivery,
                )),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(in_caller(cx), [], "handed over is not yet taken");

    busy.play([AgentEvent::SteerAccepted { request_id }]);
    busy.fence(cx, "busy");
    idle.play([AgentEvent::TurnAccepted { delivery_id }]);
    idle.fence(cx, "idle");
    let queued = cx
        .seen()
        .status("busy")
        .queued_messages
        .iter()
        .find(|message| message.message_id.as_deref() == Some(waiting.as_str()))
        .unwrap()
        .id;
    let drop = ControlOp::ControlThread(ControlThreadParams {
        changes: vec![RunChange {
            thread_id: "busy".into(),
            op: RunOp::DropQueued { id: queued },
        }],
        request_id: None,
    });
    state.control_op(cx, "caller", drop).unwrap();
    cx.run_until_seen(|view| view.records("caller").len() >= 3);
    assert_eq!(
        in_caller(cx),
        [
            (
                "busy".to_owned(),
                action::MESSAGE_DELIVERED.to_owned(),
                steered.clone(),
                Some(DeliveryHow::Steered)
            ),
            (
                "idle".to_owned(),
                action::MESSAGE_DELIVERED.to_owned(),
                started.clone(),
                Some(DeliveryHow::Started)
            ),
            (
                "busy".to_owned(),
                action::MESSAGE_DROPPED.to_owned(),
                waiting,
                None
            ),
        ]
    );

    let carried = |cx: &TestAppContext, id: &str, text: &str| {
        cx.seen()
            .records(id)
            .iter()
            .find_map(|record| match &record.event {
                AgentEvent::SteerRequested { text: said, .. }
                | AgentEvent::ItemCompleted(agent::ThreadItem {
                    content: ItemContent::UserMessage { text: said, .. },
                    ..
                }) if said == text => Some((
                    record
                        .sender
                        .as_ref()
                        .map(|sender| sender.thread_id.clone()),
                    record.delivery.as_ref().map(|delivery| delivery.how),
                    record.delivery.as_ref().and_then(|d| d.message_id.clone()),
                )),
                _ => None,
            })
    };
    assert_eq!(
        [
            carried(cx, "busy", "for busy"),
            carried(cx, "idle", "for idle")
        ],
        [
            Some((
                Some("caller".into()),
                Some(DeliveryHow::Steered),
                Some(steered)
            )),
            Some((
                Some("caller".into()),
                Some(DeliveryHow::Started),
                Some(started)
            )),
        ]
    );
}

#[test]
fn a_message_a_provider_cannot_steer_waits_for_the_turn_and_says_why() {
    use tcode_core::session::DeliveryHow;
    let store = TestStore::new("tcode-control-unsteerable");
    let root = store.root().clone();
    store.thread_in(
        "caller",
        ProviderKind::ClaudeCode,
        "p",
        &root.join("caller"),
        |_| {},
    );
    store.thread_in(
        "cursor",
        ProviderKind::Cursor,
        "p",
        &root.join("cursor"),
        |_| {},
    );
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &store);
    let cursor = first_turn(&state, cx, &providers, "cursor", 0);
    let answer = state
        .control_op(cx, "caller", send_to("cursor", None))
        .unwrap();
    assert_eq!(
        (
            &answer["results"][0]["delivery"],
            &answer["results"][0]["reason"]
        ),
        (&json!("queued_unsupported"), &json!("queued"))
    );
    cursor.fence(cx, "cursor");
    assert_eq!(
        cx.seen().status("cursor").queued_messages[0].pending,
        Some(QueuedPending::Unsupported)
    );

    cursor.play([turn_completed()]);
    let (delivery_id, text) = cursor.next_turn(cx);
    assert_eq!(text, "for cursor");
    cursor.play([AgentEvent::TurnAccepted { delivery_id }]);
    cursor.fence(cx, "cursor");
    let how = cx.seen().records("cursor").iter().rev().find_map(|record| {
        record
            .delivery
            .as_ref()
            .filter(|_| record.origin == Some(MessageOrigin::Agent))
            .map(|delivery| delivery.how)
    });
    assert_eq!(how, Some(DeliveryHow::AfterTurn));
}

#[test]
fn control_thread_drops_a_queued_message_keeps_the_permission_mode_and_forks() {
    let store = TestStore::new("tcode-control-thread");
    let root = store.root().clone();
    store.thread_in(
        "caller",
        ProviderKind::ClaudeCode,
        "p",
        &root.join("caller"),
        |_| {},
    );
    store.thread_in(
        "queued",
        ProviderKind::Codex,
        "p",
        &root.join("queued"),
        |_| {},
    );
    for id in ["source", "history"] {
        store.thread_in(id, ProviderKind::Codex, "p", &root.join(id), |m| {
            m.resume_cursor = Some(agent::ResumeCursor(json!({"thread_id": "t"})));
        });
    }
    for (ts, event) in [
        ev::user("first", "first"),
        ev::turn_done("t1"),
        ev::user("second", "second"),
        AgentEvent::TurnCheckpoint {
            turn_id: String::new(),
            checkpoint_id: "t2".into(),
        },
    ]
    .into_iter()
    .enumerate()
    {
        store
            .append_event("history", 1_000 + ts as u64, &event)
            .unwrap();
    }
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    state.open(cx, "history");
    first_turn(&state, cx, &providers, "queued", 0);
    state.cmd_ok(
        cx,
        Command::ScheduleTurn {
            session_id: "queued".into(),
            text: "from the user".into(),
            attachment_paths: Vec::new(),
            due: TurnDue::AfterSecs(3600),
        },
    );
    let sent = ControlOp::SendMessage(SendMessageParams {
        thread_ids: vec!["queued".into()],
        text: "from an agent".into(),
        mode: Some(SendMode::Queue),
        attachments: None,
        request_id: None,
    });
    state.control_op(cx, "caller", sent).unwrap();
    cx.run_until_parked();
    let waiting = |cx: &TestAppContext| {
        cx.seen()
            .status("queued")
            .queued_messages
            .iter()
            .map(|m| (m.id, m.text.clone()))
            .collect::<Vec<_>>()
    };
    let agent = waiting(cx)
        .into_iter()
        .find(|(_, t)| t == "from an agent")
        .unwrap()
        .0;

    let change = |thread_id: &str, op: RunOp| {
        ControlOp::ControlThread(ControlThreadParams {
            changes: vec![RunChange {
                thread_id: thread_id.into(),
                op,
            }],
            request_id: None,
        })
    };
    let dropped = state
        .control_op(
            cx,
            "caller",
            change("queued", RunOp::DropQueued { id: agent }),
        )
        .unwrap();
    assert_eq!(dropped["results"][0]["outcome"], "applied");
    let permitted = state
        .control_op(
            cx,
            "caller",
            change(
                "queued",
                RunOp::SetOption {
                    id: "permissions".into(),
                    value: json!("full_access"),
                },
            ),
        )
        .unwrap();
    assert_eq!(permitted["results"][0]["outcome"], "failed");
    cx.run_until_parked();
    assert_ne!(
        permission(cx.seen().session("queued").unwrap()),
        Some(&json!("full_access"))
    );
    assert_eq!(
        waiting(cx).into_iter().map(|(_, t)| t).collect::<Vec<_>>(),
        ["from the user"]
    );

    let forked = state
        .control_op(cx, "caller", change("source", RunOp::Fork))
        .unwrap();
    assert_eq!(forked["results"][0]["outcome"], "applied");
    let fork = forked["results"][0]["new_thread_id"].as_str().unwrap();
    assert_ne!(fork, "source");
    cx.run_until_parked();
    assert!(cx.seen().session(fork).is_some());

    let refused = state
        .control_op(cx, "caller", change("history", RunOp::ForkAt { turn: 3 }))
        .unwrap();
    assert_eq!(refused["results"][0]["outcome"], "failed");
    let forked = state
        .control_op(cx, "caller", change("history", RunOp::ForkAt { turn: 0 }))
        .unwrap();
    assert_eq!(forked["results"][0]["outcome"], "applied");
    let fork_id = forked["results"][0]["new_thread_id"].as_str().unwrap();
    cx.run_until_parked();
    let fork = cx.seen().session(fork_id).unwrap();
    assert_eq!(
        fork.fork_origin.as_ref().map(|o| o.thread_id.as_str()),
        Some("history")
    );
    assert_eq!(
        fork.pending_fork,
        Some(agent::ForkPoint::Before {
            checkpoint_id: "t2".into()
        })
    );
}

#[test]
fn git_answers_with_the_outcome_and_refuses_unsafe_checkouts() {
    let store = TestStore::new("tcode-control-git");
    let root = store.root().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    for args in [
        &["init", "-b", "main"][..],
        &["config", "commit.gpgsign", "false"],
        &["config", "core.hooksPath", ".no-hooks"],
        &["config", "user.name", "tcode"],
        &["config", "user.email", "tcode@localhost"],
    ] {
        run_git(&root, args).unwrap();
    }
    std::fs::write(root.join("tracked.txt"), "initial\n").unwrap();
    run_git(&root, &["add", "tracked.txt"]).unwrap();
    run_git(&root, &["commit", "-m", "initial"]).unwrap();
    run_git(&root, &["branch", "topic"]).unwrap();
    std::fs::write(root.join("tracked.txt"), "changed\n").unwrap();

    store.thread_in(
        "caller",
        ProviderKind::ClaudeCode,
        "p",
        &store.root().join("caller"),
        |_| {},
    );
    store.thread_in("target", ProviderKind::Codex, "p", &root, |_| {});
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &store);
    let git = |cx: &mut TestAppContext, op: GitOp| {
        state
            .control_op(
                cx,
                "caller",
                ControlOp::Git(GitParams {
                    thread_id: "target".into(),
                    op,
                }),
            )
            .unwrap()
    };
    let checkout = || GitOp::CheckoutBranch {
        branch: "topic".into(),
    };

    assert_eq!(git(cx, checkout())["outcome"], "failed");
    let committed = git(
        cx,
        GitOp::Commit {
            message: "Record the change".into(),
            included: None,
        },
    );
    assert_eq!(committed["outcome"], "applied");
    assert!(
        committed["output"]
            .as_str()
            .unwrap()
            .contains("Record the change")
    );

    let target = first_turn(&state, cx, &providers, "target", 0);
    assert_eq!(git(cx, checkout())["outcome"], "skipped");
    target.play([turn_completed()]);
    cx.run_until_seen(|v| v.status("target").running_turn.is_none());

    assert_eq!(git(cx, checkout())["outcome"], "applied");
    assert_eq!(
        run_git(&root, &["branch", "--show-current"])
            .unwrap()
            .trim(),
        "topic"
    );
}

#[test]
fn move_thread_moves_the_caller_and_keeps_its_turn() {
    let store = TestStore::new("tcode-control-move-thread");
    let (quick, demo) = (store.root().join("quick"), store.root().join("demo"));
    stored_project(&store, "quick", &quick, |_| {});
    stored_project(&store, "demo", &demo, |_| {});
    store.thread_in("caller", ProviderKind::ClaudeCode, "quick", &quick, |_| {});
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    let caller = first_turn(&state, cx, &providers, "caller", 0);

    let moved = state
        .control_op(
            cx,
            "caller",
            ControlOp::MoveThread(MoveThreadParams {
                thread_id: "caller".into(),
                project_id: "demo".into(),
                cwd: None,
                request_id: Some("move-2".into()),
            }),
        )
        .unwrap();
    assert_eq!(moved["project_id"], "demo");
    assert_eq!(moved["cwd"], demo.display().to_string());
    cx.run_until_parked();
    let shown = cx.seen().session("caller").unwrap();
    assert_eq!(shown.project_id.as_deref(), Some("demo"));
    assert_eq!(shown.cwd, demo);
    assert!(
        next_command(&caller.commands).is_err(),
        "turn keeps its provider"
    );
    let audits: Vec<_> = cx
        .seen()
        .timeline("caller")
        .entries
        .iter()
        .filter_map(|e| match &e.content {
            EntryContent::ControlAction(a) => Some((a.action.clone(), a.detail.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        audits,
        [(
            tcode_core::control::action::MOVE.to_owned(),
            Some(format!("demo ({})", demo.display()))
        )]
    );

    caller.play([turn_completed()]);
    assert!(matches!(caller.next_command(cx), SessionCommand::Shutdown));
}

#[test]
fn a_thread_under_a_collaboration_is_told_it_and_starts_its_collaborators_only() {
    use tcode_core::collaboration::{
        Collaboration, CollaborationMember, ModelGuide, ModelRef, Templates,
    };
    use tcode_core::control::{AgentGrant, AgentScope, ModelGrant};
    use tcode_protocol::InjectedChannel;

    let store = TestStore::new("tcode-control-collaboration");
    let root = store.root().join("project");
    stored_project(&store, "a", &root, |_| {});
    store.thread_in("lead", ProviderKind::Codex, "a", &root, |_| {});
    let cx = &mut TestAppContext::default();
    let (state, providers) = controlled_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    let model = |provider, m: &str| ModelRef {
        provider,
        profile_id: None,
        model: m.into(),
    };
    state.patch(
        cx,
        SettingsPatch::SaveCollaboration(Collaboration {
            id: "delivery".into(),
            name: "Delivery".into(),
            lead: model(ProviderKind::ClaudeCode, "decider"),
            lead_effort: None,
            kind: None,
            lead_mandate: String::new(),
            members: vec![CollaborationMember {
                id: "m".into(),
                model: model(ProviderKind::Codex, "executor"),
                mandate: "Implements what it is handed.".into(),
                efforts: vec!["high".into()],
            }],
            favorite: false,
        }),
    );
    state.patch(
        cx,
        SettingsPatch::ModelGuide(ModelGuide {
            model: model(ProviderKind::Codex, "executor"),
            text: "Brief it one change at a time.".into(),
            thread_id: None,
            researched_at: None,
        }),
    );

    state.open(cx, "lead");
    state.cmd_ok(
        cx,
        Command::SetActiveCollaboration {
            session_id: "lead".into(),
            collaboration_id: "delivery".into(),
        },
    );
    let lead = first_turn(&state, cx, &providers, "lead", 0);
    assert_eq!(lead.provider, ProviderKind::ClaudeCode);
    assert_eq!(lead.options.model.as_deref(), Some("decider"));
    let brief = lead
        .options
        .instructions
        .clone()
        .expect("lead is told the collaboration");
    assert!(!brief.contains(&Templates::bundled().lead), "{brief}");
    assert!(brief.contains("Implements what it is handed."), "{brief}");
    assert!(brief.contains("Brief it one change at a time."), "{brief}");
    lead.fence(cx, "lead");
    let disclosed = cx.seen().status("lead").injected_tools.clone().unwrap();
    assert!(disclosed.instructions.iter().any(|t| {
        t.channel == InjectedChannel::Collaboration(agent::InstructionChannel::SessionAppend)
            && t.text == brief
    }));

    let with = |req: &str, subagent: bool, m: &str, opts: Option<_>| {
        start_with("a", |p| {
            p.request_id = req.into();
            p.subagent = subagent.then_some(true);
            p.model = Some(m.into());
            p.options = opts;
        })
    };
    let collaborator = state
        .control_op(cx, "lead", with("collaborator", true, "executor", None))
        .unwrap();
    let effort = |meta: &SessionMeta| {
        meta.option_selections
            .iter()
            .find(|s| s.id == agent::EFFORT_OPTION_ID)
            .map(|s| s.value.clone())
    };
    let started = cx
        .seen()
        .session(collaborator["thread_id"].as_str().unwrap())
        .unwrap()
        .clone();
    assert_eq!(effort(&started), Some(json!("high")));
    let low = [(agent::EFFORT_OPTION_ID.to_owned(), json!("low"))]
        .into_iter()
        .collect();
    assert!(
        state
            .control_op(cx, "lead", with("lighter", true, "executor", Some(low)))
            .is_err()
    );
    assert!(
        state
            .control_op(cx, "lead", with("other-subagent", true, "another", None))
            .is_err()
    );
    assert!(
        state
            .control_op(cx, "lead", with("other-thread", false, "another", None))
            .is_ok()
    );

    state.patch(
        cx,
        SettingsPatch::ControlAgents(AgentScope::Only(vec![AgentGrant {
            profile_id: "codex".into(),
            models: ModelGrant::Only(vec!["executor".into()]),
            acp_agents: Vec::new(),
        }])),
    );
    assert!(
        state
            .control_op(cx, "lead", with("withheld", false, "another", None))
            .is_err()
    );
    assert!(
        state
            .control_op(cx, "lead", with("let", false, "executor", None))
            .is_ok()
    );
    let listed = state
        .control_op(cx, "lead", ControlOp::ListProviders(Default::default()))
        .unwrap();
    let listed: Vec<_> = listed["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["kind"].as_str().unwrap(),
                &r["profiles"][0]["startable_models"],
            )
        })
        .collect();
    assert_eq!(listed, [("codex", &json!(["executor"]))]);
}

#[test]
fn starting_a_collaboration_leads_it_with_the_preset_lead_and_nothing_the_caller_names() {
    use tcode_core::collaboration::{Collaboration, CollaborationMember, ModelRef};

    let store = TestStore::new("tcode-control-start-collaboration");
    let root = store.root().join("project");
    stored_project(&store, "a", &root, |_| {});
    store.thread_in("caller", ProviderKind::Codex, "a", &root, |_| {});
    let cx = &mut TestAppContext::default();
    let (state, _providers) = controlled_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    let model = |provider, m: &str| ModelRef {
        provider,
        profile_id: None,
        model: m.into(),
    };
    state.patch(
        cx,
        SettingsPatch::SaveCollaboration(Collaboration {
            id: "delivery".into(),
            name: "Delivery".into(),
            lead: model(ProviderKind::ClaudeCode, "decider"),
            lead_effort: None,
            kind: None,
            lead_mandate: String::new(),
            members: vec![CollaborationMember {
                id: "m".into(),
                model: model(ProviderKind::Codex, "executor"),
                mandate: "Implements what it is handed.".into(),
                efforts: Vec::new(),
            }],
            favorite: false,
        }),
    );
    state.open(cx, "caller");

    let dispatch = |req: &str, edit: fn(&mut StartThreadParams)| {
        start_with("a", |p| {
            p.request_id = req.into();
            p.provider = None;
            p.collaboration = Some("delivery".into());
            edit(p);
        })
    };
    let started = state
        .control_op(cx, "caller", dispatch("lead-it", |_| {}))
        .unwrap();
    let meta = cx
        .seen()
        .session(started["thread_id"].as_str().unwrap())
        .unwrap()
        .clone();
    assert_eq!(meta.collaboration_id.as_deref(), Some("delivery"));
    assert_eq!(meta.provider, ProviderKind::ClaudeCode);
    assert_eq!(meta.model.as_deref(), Some("decider"));
    assert_eq!(meta.parent_session_id, None);

    for (req, edit) in [
        (
            "names-a-model",
            (|p: &mut StartThreadParams| p.model = Some("decider".into()))
                as fn(&mut StartThreadParams),
        ),
        ("names-a-provider", |p| p.provider = Some("claude".into())),
        ("as-a-subagent", |p| p.subagent = Some(true)),
        ("unknown-preset", |p| {
            p.collaboration = Some("absent".into())
        }),
    ] {
        assert!(
            state.control_op(cx, "caller", dispatch(req, edit)).is_err(),
            "{req}"
        );
    }

    state.cmd_ok(
        cx,
        Command::SetActiveCollaboration {
            session_id: "caller".into(),
            collaboration_id: "delivery".into(),
        },
    );
    assert!(
        state
            .control_op(cx, "caller", dispatch("nested", |_| {}))
            .is_err(),
        "a collaboration starts its collaborators, not another collaboration"
    );
}

#[test]
fn only_the_thread_researching_a_guide_is_given_the_tool_that_writes_it() {
    use control_mcp::SetModelGuideParams;
    use tcode_core::collaboration::ModelRef;

    let store = TestStore::new("tcode-control-model-guide");
    let root = store.root().join("project");
    stored_project(&store, "a", &root, |_| {});
    let researched = ModelRef {
        provider: ProviderKind::Codex,
        profile_id: None,
        model: "executor".into(),
    };
    store.thread_in("research", ProviderKind::Codex, "a", &root, |m| {
        m.guide_for = Some(researched.clone())
    });
    store.thread_in("other", ProviderKind::Codex, "a", &root, |_| {});
    let cx = &mut TestAppContext::default();
    let (state, _providers) = controlled_host(cx, &store);
    state.open(cx, "research");
    state.open(cx, "other");
    let offered = |cx: &TestAppContext, id: &str| {
        cx.seen()
            .status(id)
            .injected_tools
            .as_ref()
            .unwrap()
            .tools
            .iter()
            .any(|(n, _)| n == "set_model_guide")
    };
    assert!(offered(cx, "research"));
    assert!(!offered(cx, "other"));

    let write = || {
        ControlOp::SetModelGuide(SetModelGuideParams {
            guide: "Brief it one change at a time.".into(),
        })
    };
    assert!(state.control_op(cx, "other", write()).is_err());
    state.control_op(cx, "research", write()).unwrap();
    let guides = state.read(|s| s.settings.model_guides.clone());
    assert_eq!(guides.len(), 1, "{guides:?}");
    assert_eq!(guides[0].model, researched);
    assert_eq!(guides[0].text, "Brief it one change at a time.");
    assert_eq!(guides[0].thread_id.as_deref(), Some("research"));
}

#[test]
fn start_thread_rejects_raw_agent_mention_urls_with_split_field_hints() {
    let store = TestStore::new("tcode-control-agent-mention-hint");
    let root = store.root().join("project");
    stored_project(&store, "a", &root, |_| {});
    store.thread_in("lead", ProviderKind::ClaudeCode, "a", &root, |_| {});
    let cx = &mut TestAppContext::default();
    let (state, _providers) = controlled_host(cx, &store);

    let in_provider = state
        .control_op(
            cx,
            "lead",
            ControlOp::StartThread(StartThreadParams {
                project_id: None,
                cwd: None,
                workspace: None,
                subagent: Some(true),
                provider: Some("tcode-agent://codex/gpt-5.4".into()),
                collaboration: None,
                acp_agent: None,
                model: None,
                profile: None,
                options: None,
                title: None,
                message: "review".into(),
                notify: None,
                attachments: None,
                request_id: "r1".into(),
            }),
        )
        .unwrap_err();
    assert!(in_provider.contains("provider: \"codex\""), "{in_provider}");
    assert!(in_provider.contains("model: \"gpt-5.4\""), "{in_provider}");

    let in_model = state
        .control_op(
            cx,
            "lead",
            ControlOp::StartThread(StartThreadParams {
                project_id: None,
                cwd: None,
                workspace: None,
                subagent: Some(true),
                provider: Some("claude".into()),
                collaboration: None,
                acp_agent: None,
                model: Some("tcode-agent://acp/devin?model=sonnet".into()),
                profile: None,
                options: None,
                title: None,
                message: "review".into(),
                notify: None,
                attachments: None,
                request_id: "r2".into(),
            }),
        )
        .unwrap_err();
    assert!(in_model.contains("provider: \"acp\""), "{in_model}");
    assert!(in_model.contains("acp_agent: \"devin\""), "{in_model}");
    assert!(
        in_model.contains("options: {\"acp:model\": \"sonnet\"}"),
        "{in_model}"
    );
}

#[test]
fn start_thread_takes_only_the_options_list_providers_names() {
    let store = TestStore::new("tcode-control-start-options");
    let select = |id: &str, values: &[&str]| {
        agent::OptionDescriptor::select(
            id,
            id,
            values
                .iter()
                .map(|value| agent::SelectOption::new(*value, *value))
                .collect(),
        )
    };
    let model = |id: &str, options| agent::ModelSpec {
        options,
        ..ev::model_spec(id, id == "large")
    };
    let effort = select(agent::EFFORT_OPTION_ID, &["low", "high"]);
    let models = [
        model(
            "large",
            vec![
                effort.clone(),
                agent::OptionDescriptor::boolean("fastMode", "Fast"),
            ],
        ),
        model("small", vec![effort]),
    ];
    store.save_models(ProviderKind::Codex, &models).unwrap();
    let cx = &mut TestAppContext::default();
    let (_, state, _providers) = host_with_caller(&store, cx);

    let listed = state
        .control_op(cx, "caller", ControlOp::ListProviders(Default::default()))
        .unwrap();
    let codex = listed["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|provider| provider["kind"] == "codex")
        .unwrap();
    assert_eq!(
        (&codex["options"], &codex["model_options"]),
        (
            &json!({"reasoningEffort": ["low", "high"], "fastMode": "boolean"}),
            &json!([{"models": ["small"], "options": {"reasoningEffort": ["low", "high"]}}])
        )
    );

    let with = |request: &str, model: &str, key: &str, value: serde_json::Value| {
        start_with("a", |p| {
            p.request_id = request.into();
            p.model = Some(model.into());
            p.options = Some([(key.to_owned(), value)].into_iter().collect());
        })
    };
    for (model, key, value) in [
        ("large", "effort", json!("high")),
        ("large", "fastMode", json!("true")),
        ("large", "reasoningEffort", json!(3)),
        ("small", "fastMode", json!(true)),
        ("ours-only", "reasoning_effort", json!("high")),
    ] {
        let refusal = state
            .control_op(cx, "caller", with("refused", model, key, value))
            .unwrap_err();
        assert!(
            refusal.contains(key) && refusal.contains(r#""reasoningEffort":["low","high"]"#),
            "{refusal}"
        );
    }
    cx.run_until_parked();
    assert!(started(cx).is_empty());
    let taken = with("taken", "large", "fastMode", json!(true));
    state.control_op(cx, "caller", taken).unwrap();
}

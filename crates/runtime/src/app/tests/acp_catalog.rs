use super::*;

const AGENT: &str = "custom:agy";
const OTHER: &str = "custom:other";

fn installed(id: &str) -> InstalledAgent {
    InstalledAgent {
        id: id.into(),
        name: id.into(),
        version: String::new(),
        icon: None,
        launch: agent::AcpLaunch::Custom {
            command: id.into(),
            args: Vec::new(),
            env: Vec::new(),
        },
        enabled: true,
        env: Vec::new(),
        hidden_models: Vec::new(),
        launch_args: None,
    }
}

fn select(
    id: &str,
    role: agent::OptionRole,
    values: &[&str],
    default: &str,
) -> agent::OptionDescriptor {
    agent::OptionDescriptor::Select {
        id: id.into(),
        label: id.into(),
        options: values
            .iter()
            .map(|v| agent::SelectOption {
                approval: agent::approval_class(ProviderKind::Acp, id, v),
                ..agent::SelectOption::new(*v, *v)
            })
            .collect(),
        default_value: Some(default.into()),
        role,
        apply: agent::ApplyTiming::Live,
        recommended: None,
        permissive: None,
        minimum: None,
    }
}

fn catalog() -> agent::AcpCatalog {
    agent::AcpCatalog {
        models: vec![
            model_spec("model-a", "MODEL-A", true),
            model_spec("model-b", "MODEL-B", false),
        ],
        options: vec![
            select(
                agent::ACP_MODE_OPTION_ID,
                agent::OptionRole::Permission,
                &["default", "yolo"],
                "default",
            ),
            select(
                agent::EFFORT_OPTION_ID,
                agent::OptionRole::Effort,
                &["low", "high"],
                "low",
            ),
        ],
    }
}

fn acp_store(prefix: &str) -> (TestStore, Project) {
    let store = TestStore::new(prefix);
    let project = Project::from_root(store.root().join("project"));
    fs::create_dir_all(&project.root).unwrap();
    store.upsert_project(&project).unwrap();
    let mut settings = Settings::default();
    for id in [AGENT, OTHER] {
        settings.acp_agents.insert(id.into(), installed(id));
    }
    store.save_settings(&settings);
    store.save_acp_catalog(AGENT, &catalog()).unwrap();
    (store, project)
}

fn new_draft(state: &TestEntity, cx: &mut TestAppContext, project: &Project) -> String {
    let CommandResponse::SessionId(Some(draft)) = state.cmd_ok(
        cx,
        Command::StartDraft {
            project_id: project.id.clone(),
            cwd: project.root.clone(),
        },
    ) else {
        panic!("expected a draft");
    };
    state.open(cx, &draft);
    draft
}

fn choose_agent(id: &str, agent: &str, model: Option<&str>) -> Command {
    Command::SetActiveAcpAgent {
        session_id: id.into(),
        id: agent.into(),
        model: model.map(Into::into),
    }
}

fn value<'a>(selections: &'a [OptionSelection], id: &str) -> Option<&'a serde_json::Value> {
    selections.iter().find(|s| s.id == id).map(|s| &s.value)
}

fn roles(status: &SessionStatus) -> Vec<(&str, agent::OptionRole)> {
    status
        .provider_option_descriptors
        .iter()
        .map(|d| match d {
            agent::OptionDescriptor::Select { id, role, .. }
            | agent::OptionDescriptor::Boolean { id, role, .. } => (id.as_str(), *role),
        })
        .collect()
}

fn stored_acp(store: &TestStore, project: &Project, model: &str) {
    stored_thread(store, "thread", ProviderKind::Acp, &project.root, |m| {
        m.project_id = Some(project.id.clone());
        m.acp_agent_id = Some(AGENT.into());
        m.model = Some(model.into());
    });
}

#[test]
fn an_acp_draft_starts_on_the_agents_catalog_and_keeps_what_the_user_chose() {
    let cx = &mut TestAppContext::default();
    let (store, project) = acp_store("tcode-acp-draft-catalog");
    let (state, _providers) = played_host(cx, &store);
    let draft = new_draft(&state, cx, &project);

    state.cmd_ok(cx, choose_agent(&draft, AGENT, None));
    let status = cx.seen().status(&draft);
    assert_eq!(status.acp_agent_id.as_deref(), Some(AGENT));
    assert_eq!(status.requested_model.as_deref(), Some("model-a"));
    assert_eq!(
        roles(status),
        [
            (agent::ACP_MODE_OPTION_ID, agent::OptionRole::Permission),
            (agent::EFFORT_OPTION_ID, agent::OptionRole::Effort)
        ]
    );
    assert_eq!(
        value(
            &status.provider_option_selections,
            agent::ACP_MODE_OPTION_ID
        ),
        Some(&serde_json::json!("default"))
    );
    assert!(status.provider_option_requested_selections.is_empty());

    set_option(
        &state,
        cx,
        &draft,
        agent::ACP_MODE_OPTION_ID,
        serde_json::json!("yolo"),
    );
    state.cmd_ok(cx, choose_agent(&draft, AGENT, Some("model-b")));
    let status = cx.seen().status(&draft);
    assert_eq!(status.requested_model.as_deref(), Some("model-b"));
    assert_eq!(
        status.provider_option_requested_selections,
        [ev::select(agent::ACP_MODE_OPTION_ID, "yolo")]
    );
    assert_eq!(roles(status).len(), 2);
}

#[test]
fn hidden_acp_models_are_skipped_for_new_and_reused_drafts_only() {
    let cx = &mut TestAppContext::default();
    let (store, project) = acp_store("tcode-acp-visibility");
    stored_acp(&store, &project, "model-a");
    let (state, _providers) = played_host(cx, &store);
    state.open(cx, "thread");
    let hide = |model: &str| Command::UpdateAcpAgent {
        id: AGENT.into(),
        patch: AcpAgentPatch::SetModelShown {
            model: model.into(),
            shown: false,
        },
    };
    state.cmd_ok(cx, hide("model-a"));
    let draft = new_draft(&state, cx, &project);
    let status = cx.seen().status(&draft);
    assert_eq!(status.acp_agent_id.as_deref(), Some(AGENT));
    assert_eq!(status.requested_model.as_deref(), Some("model-b"));
    state.cmd_ok(cx, choose_agent(&draft, OTHER, None));
    state.cmd_ok(cx, choose_agent(&draft, AGENT, None));
    assert_eq!(
        cx.seen().status(&draft).requested_model.as_deref(),
        Some("model-b")
    );

    state.cmd_ok(cx, hide("model-b"));
    assert_eq!(new_draft(&state, cx, &project), draft);
    assert_ne!(cx.seen().status(&draft).provider, ProviderKind::Acp);
    for provider in ProviderKind::NATIVE {
        state.cmd_ok(
            cx,
            Command::UpdateProfileSettings {
                profile_id: Settings::builtin_profile_id(provider).into(),
                patch: ProfileSettingsPatch::SetEnabled { enabled: false },
            },
        );
    }
    assert_eq!(new_draft(&state, cx, &project), draft);
    assert_eq!(
        cx.seen().status(&draft).acp_agent_id.as_deref(),
        Some(OTHER)
    );
    state.open(cx, "thread");
    assert_eq!(
        cx.seen().status("thread").requested_model.as_deref(),
        Some("model-a")
    );
    state.cmd_ok(cx, Command::ShutdownAllAndFlush);
    let settings = SettingsStore::new(store.root().clone()).try_load().unwrap();
    assert_eq!(
        settings.acp_agents[AGENT].hidden_models,
        ["model-a", "model-b"]
    );
    assert!(settings.acp_agents[OTHER].hidden_models.is_empty());
    assert_eq!(store.load_acp_catalog(AGENT), Some(catalog()));
}

#[test]
fn a_mode_a_thread_runs_in_reaches_neither_the_catalog_nor_a_new_draft() {
    let cx = &mut TestAppContext::default();
    let (store, project) = acp_store("tcode-acp-live-mode");
    stored_acp(&store, &project, "model-b");
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Providers);
    let provider = first_turn(&state, cx, &providers, "thread", 0);
    provider.play([
        AgentEvent::ProviderOptions {
            descriptors: catalog().options,
            selections: vec![ev::select(agent::ACP_MODE_OPTION_ID, "yolo")],
        },
        completed_turn("turn"),
    ]);
    cx.run_until_seen(|v| v.status("thread").running_turn.is_none());
    assert_eq!(
        value(
            &cx.seen()
                .status("thread")
                .provider_option_requested_selections,
            agent::ACP_MODE_OPTION_ID
        ),
        Some(&serde_json::json!("yolo"))
    );

    let draft = new_draft(&state, cx, &project);
    let status = cx.seen().status(&draft);
    assert_eq!(status.acp_agent_id.as_deref(), Some(AGENT));
    assert_eq!(status.requested_model.as_deref(), Some("model-b"));
    assert_eq!(
        value(
            &status.provider_option_selections,
            agent::ACP_MODE_OPTION_ID
        ),
        Some(&serde_json::json!("default"))
    );
    assert_eq!(
        value(
            &status.provider_option_requested_selections,
            agent::ACP_MODE_OPTION_ID
        ),
        None
    );
    assert_eq!(store.load_acp_catalog(AGENT), Some(catalog()));
    assert_eq!(cx.seen().providers().acp_models[AGENT], catalog().models);
}

#[test]
fn the_models_a_session_reports_become_its_agents() {
    let cx = &mut TestAppContext::default();
    let (store, project) = acp_store("tcode-acp-session-models");
    stored_acp(&store, &project, "model-b");
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Providers);
    let provider = first_turn(&state, cx, &providers, "thread", 0);
    provider.play([AgentEvent::ProviderModels {
        models: vec![
            model_spec("model-a", "MODEL-A", false),
            model_spec("model-b", "MODEL-B", true),
            model_spec("model-c", "MODEL-C", false),
        ],
    }]);
    let offered = vec![
        model_spec("model-a", "MODEL-A", true),
        model_spec("model-b", "MODEL-B", false),
        model_spec("model-c", "MODEL-C", false),
    ];
    cx.run_until_seen(|v| v.providers().acp_models[AGENT] == offered);
    assert_eq!(
        store.load_acp_catalog(AGENT),
        Some(agent::AcpCatalog {
            models: offered,
            options: catalog().options
        })
    );
}

#[test]
fn a_space_refuses_an_acp_agents_default_model_it_does_not_allow() {
    let cx = &mut TestAppContext::default();
    let (store, project) = acp_store("tcode-acp-space-model");
    stored_thread(&store, "thread", ProviderKind::Codex, &project.root, |m| {
        m.project_id = Some(project.id.clone())
    });
    let (state, _providers) = played_host(cx, &store);
    state.open(cx, "thread");
    let member = tcode_protocol::Principal::Space {
        policy_revision: 1,
        space_id: "s".into(),
        space_name: "Shared".into(),
        project_ids: vec![project.id.clone()],
        device_id: "phone".into(),
        device_name: "Phone".into(),
        policy: tcode_protocol::SpacePolicy {
            agents: tcode_protocol::AgentScope::Only(vec![tcode_protocol::AgentGrant {
                profile_id: Settings::builtin_profile_id(ProviderKind::Acp).into(),
                models: tcode_protocol::ModelGrant::Only(vec!["model-b".into()]),
                acp_agents: vec![AGENT.into()],
            }]),
            ..tcode_protocol::SpacePolicy::unrestricted()
        },
    };
    state
        .query_as(cx, member.clone(), tcode_protocol::Query::Ping)
        .unwrap();
    let refused = state
        .command_as(cx, member.clone(), choose_agent("thread", AGENT, None))
        .unwrap_err();
    assert_eq!(refused.code, "space_policy");
    assert_eq!(cx.seen().status("thread").provider, ProviderKind::Codex);
    state
        .command_as(cx, member, choose_agent("thread", AGENT, Some("model-b")))
        .unwrap();
    let status = cx.seen().status("thread");
    assert_eq!(status.acp_agent_id.as_deref(), Some(AGENT));
    assert_eq!(status.requested_model.as_deref(), Some("model-b"));
}

#[test]
fn another_model_of_the_agent_applies_live_and_another_agent_relays() {
    let cx = &mut TestAppContext::default();
    let (store, project) = acp_store("tcode-acp-model-switch");
    let effort = ev::select(agent::EFFORT_OPTION_ID, "high");
    stored_thread(&store, "thread", ProviderKind::Acp, &project.root, |m| {
        m.project_id = Some(project.id.clone());
        m.acp_agent_id = Some(AGENT.into());
        m.model = Some("model-a".into());
        m.option_selections.push(effort.clone());
    });
    let (state, providers) = played_host(cx, &store);
    let provider = first_turn(&state, cx, &providers, "thread", 0);
    provider.play([completed_turn("turn")]);
    cx.run_until_seen(|v| v.status("thread").running_turn.is_none());

    state.cmd_ok(cx, choose_agent("thread", AGENT, Some("model-b")));
    assert!(cx.seen().status("thread").relay_confirmation.is_none());
    state.send(cx, "thread", "next");
    let SessionCommand::ApplySettings {
        model,
        option_selections,
    } = provider.next_command(cx)
    else {
        panic!("expected ApplySettings");
    };
    assert_eq!(model.as_deref(), Some("model-b"));
    assert_eq!(option_selections, [effort]);
    provider.play([AgentEvent::SettingsApplied { applied: true }]);
    provider.start_turn(cx, "turn-2");
    provider.play([completed_turn("turn-2")]);
    cx.run_until_seen(|v| v.status("thread").running_turn.is_none());
    assert_eq!(providers.count(), 1);

    state.cmd_ok(cx, choose_agent("thread", OTHER, None));
    let status = cx.seen().status("thread");
    assert_eq!(status.acp_agent_id.as_deref(), Some(OTHER));
    assert!(status.relay_confirmation.is_some());
}

#[test]
fn a_stored_acp_model_selection_is_the_model_the_thread_starts_on() {
    let cx = &mut TestAppContext::default();
    let (store, project) = acp_store("tcode-acp-stored-model");
    let effort = ev::select(agent::EFFORT_OPTION_ID, "high");
    stored_thread(&store, "thread", ProviderKind::Acp, &project.root, |m| {
        m.project_id = Some(project.id.clone());
        m.acp_agent_id = Some(AGENT.into());
        m.model = Some("model-a".into());
        m.option_selections = vec![
            ev::select(agent::ACP_MODEL_OPTION_ID, "model-b"),
            effort.clone(),
        ];
    });
    let (state, providers) = played_host(cx, &store);
    let provider = first_turn(&state, cx, &providers, "thread", 0);
    assert_eq!(provider.options.model.as_deref(), Some("model-b"));
    assert_eq!(provider.options.option_selections, [effort]);
    assert_eq!(
        cx.seen().status("thread").requested_model.as_deref(),
        Some("model-b")
    );
}

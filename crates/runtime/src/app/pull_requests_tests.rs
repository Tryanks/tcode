use super::*;
use crate::app::test_support::*;
use tcode_protocol::Command;

fn pr_launch_host(
    name: &str,
    provider: ProviderKind,
    cx: &mut TestAppContext,
) -> (
    TestStore,
    mcp_host::Host,
    crate::app::ScriptedProvider,
    smol::channel::Receiver<agent::SessionOptions>,
    TestEntity,
) {
    let store = TestStore::new(name);
    let mut host = mcp_host::Host::bind().unwrap();
    let server = pull_request_mcp::start(&mut host);
    let scripted = scripted_provider(provider);
    let (launched_tx, launched) = smol::channel::unbounded();
    let inner = scripted.launcher.clone();
    let launcher = ProviderLauncher(Arc::new(move |kind, options: agent::SessionOptions| {
        launched_tx.try_send(options.clone()).unwrap();
        (inner.0)(kind, options)
    }));
    let state = cx.new_entity({
        let mut s = TestClientState::new((*store).clone());
        s.set_provider_launcher(launcher);
        s
    });
    state.update(cx, |s, cx| {
        s.pump_pull_request_requests(Some(server), cx);
        let mut meta = SessionMeta::new(provider, PathBuf::from("/tmp/synthetic-checkout"), None);
        meta.id = "thread".into();
        store.upsert_meta(&meta).unwrap();
        s.sessions.push(meta);
        s.select_session("thread", cx);
    });
    state.dispatch_command(
        cx,
        1,
        Command::SendTurn {
            session_id: "thread".into(),
            text: "fix the build".into(),
            attachment_paths: Vec::new(),
        },
    );
    (store, host, scripted, launched, state)
}

#[test]
fn instructions_reach_the_provider_at_launch_and_no_turn_carries_them() {
    use tcode_protocol::{InjectedChannel, InjectedInstructions};
    let mut cx = TestAppContext::default();
    let (store, _host, scripted, launched, state) =
        pr_launch_host("tcode-pr-instructions", ProviderKind::ClaudeCode, &mut cx);
    let SessionCommand::SendTurn {
        text, delivery_id, ..
    } = cx.run_until_recv(&scripted.commands)
    else {
        panic!("expected a provider delivery")
    };
    assert_eq!(text, "fix the build");
    let options = launched.try_recv().unwrap();
    let linking = pull_request::linking_instructions(&pull_request::hosts_in([]));
    assert_eq!(options.instructions.as_deref(), Some(linking.as_str()));
    assert!(
        options
            .mcp_servers
            .iter()
            .any(|s| s.name == "tcode_pull_requests")
    );

    scripted
        .events
        .try_send(AgentEvent::TurnAccepted { delivery_id })
        .unwrap();
    cx.run_until(|s| {
        s.resident("thread")
            .is_some_and(|t| t.delivery_in_flight.is_none())
    });
    let stored = store
        .read_events("thread")
        .unwrap()
        .into_iter()
        .find_map(|e| match e.event {
            AgentEvent::ItemCompleted(ThreadItem {
                content: ItemContent::UserMessage { text, .. },
                ..
            }) => Some(text),
            _ => None,
        });
    assert_eq!(stored.as_deref(), Some("fix the build"));

    let disclosed = |s: &TestEntity| {
        s.read(|s| {
            s.session_status_snapshot("thread")
                .unwrap()
                .injected_tools
                .unwrap()
        })
    };
    let tools = disclosed(&state);
    assert!(tools.attached);
    assert_eq!(
        tools.instructions,
        [
            InjectedInstructions {
                channel: InjectedChannel::Linking(agent::InstructionChannel::SessionAppend),
                text: linking
            },
            InjectedInstructions {
                channel: InjectedChannel::McpServer("tcode_pull_requests".into()),
                text: pull_request_mcp::INSTRUCTIONS.into()
            },
        ]
    );

    scripted
        .events
        .try_send(AgentEvent::McpServersNotAttached)
        .unwrap();
    cx.run_until(|s| {
        !s.session_status_snapshot("thread")
            .unwrap()
            .injected_tools
            .unwrap()
            .attached
    });
    let tools = disclosed(&state);
    assert!(tools.instructions.is_empty() && !tools.tools.is_empty());
}

#[test]
fn a_provider_that_keeps_server_instructions_from_its_model_is_given_them() {
    let mut cx = TestAppContext::default();
    let (_store, _host, scripted, launched, _state) =
        pr_launch_host("tcode-pr-server-instructions", ProviderKind::Pi, &mut cx);
    let _ = cx.run_until_recv(&scripted.commands);
    let instructions = launched.try_recv().unwrap().instructions.unwrap();
    let linking = pull_request::linking_instructions(&pull_request::hosts_in([]));
    assert!(instructions.starts_with(&linking), "{instructions}");
    assert!(
        instructions.contains(pull_request_mcp::INSTRUCTIONS),
        "{instructions}"
    );
}

#[test]
fn the_agent_tools_are_disclosed_before_the_first_turn_and_follow_their_setting() {
    let store = TestStore::new("tcode-pr-tools-disclosed");
    let threads = [
        ProviderKind::ClaudeCode,
        ProviderKind::Pi,
        ProviderKind::ClaudeCode,
    ]
    .map(|provider| {
        let meta = SessionMeta::new(provider, PathBuf::from("/tmp/synthetic-checkout"), None);
        store.upsert_meta(&meta).unwrap();
        (provider, meta.id)
    });
    let scripted = scripted_provider(ProviderKind::ClaudeCode);
    let mut services = crate::pipe::HostServices {
        provider_launcher: scripted.launcher.clone(),
        ..Default::default()
    };
    services.start_mcp_servers(false);
    assert_eq!(services.mcp_unavailable, None);
    let host = crate::pipe::spawn_host((*store).clone(), services).unwrap();
    let link = host.link();
    let events = crate::pipe::p4b_tests::observed_events(&link);
    let mut disclosed_tools: HashMap<String, Option<Vec<(String, String)>>> = HashMap::new();
    let mut disclosed_once = |id: &str, withdrawn: Option<&(String, String)>| loop {
        if let Some(tools) = disclosed_tools.get(id)
            && !withdrawn.is_some_and(|t| tools.as_deref().unwrap_or_default().contains(t))
        {
            break tools.clone();
        }
        let event = events.recv_blocking().unwrap();
        if let Topic::SessionStatus { session_id } = event.topic
            && let tcode_protocol::ServerEvent::SessionStatusReplaced(status) = event.event
        {
            disclosed_tools.insert(session_id, status.injected_tools.map(|t| t.tools));
        }
    };
    let preview = preview_mcp::tool_descriptions().remove(0);
    let visualize = visualize_mcp::tool_descriptions().remove(0);
    for (provider, id) in &threads {
        link.subscribe(tcode_protocol::Subscription::new(Topic::SessionStatus {
            session_id: id.clone(),
        }))
        .unwrap();
        let tools =
            disclosed_once(id, None).unwrap_or_else(|| panic!("{provider:?}: expected tools"));
        assert!(tools.contains(&preview) && tools.contains(&visualize));
    }

    let given = |id: &str| {
        let cmd = Command::SendTurn {
            session_id: id.to_owned(),
            text: "Go".into(),
            attachment_paths: Vec::new(),
        };
        link.command_blocking(cmd).unwrap();
        scripted
            .launches
            .recv_blocking()
            .unwrap()
            .mcp_servers
            .into_iter()
            .map(|s| s.name)
            .collect::<Vec<_>>()
    };
    let [(_, first), _, (_, later)] = &threads;
    let servers = given(first);
    assert!(servers.contains(&agent::McpRegistration::SERVER_NAME_PREVIEW.to_owned()));
    assert!(servers.contains(&agent::McpRegistration::SERVER_NAME_VISUALIZE.to_owned()));

    link.command_blocking(Command::PatchSettings {
        patch: tcode_protocol::SettingsPatch::VisualizeEnabled(false),
    })
    .unwrap();
    for id in [first, later] {
        assert!(
            disclosed_once(id, Some(&visualize))
                .unwrap()
                .contains(&preview)
        );
    }
    let servers = given(later);
    assert!(servers.contains(&agent::McpRegistration::SERVER_NAME_PREVIEW.to_owned()));
    assert!(!servers.contains(&agent::McpRegistration::SERVER_NAME_VISUALIZE.to_owned()));
    host.shutdown_blocking().unwrap();
}

#[test]
fn a_threads_tools_keep_the_hosts_they_were_registered_with() {
    let store = TestStore::new("tcode-pr-tools-hosts");
    let mut cx = TestAppContext::default();
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let mut host = mcp_host::Host::bind().unwrap();
    let server = pull_request_mcp::start(&mut host);
    state.update(&mut cx, |s, cx| {
        s.pump_pull_request_requests(Some(server), cx)
    });
    let install = |s: &mut TestClientState| {
        let meta = SessionMeta::new(
            ProviderKind::ClaudeCode,
            PathBuf::from("/tmp/synthetic-checkout"),
            None,
        );
        let id = meta.id.clone();
        s.pull_request_registration_for(&meta).unwrap();
        s.sessions.push(meta.clone());
        s.install_selected(ActiveSession::new(meta, false, Vec::new()));
        id
    };
    let listed = |s: &mut TestClientState, id: &str| {
        s.session_status_snapshot(id)
            .unwrap()
            .injected_tools
            .unwrap()
            .tools
            .into_iter()
            .find(|(n, _)| n == "list_thread_pull_requests")
            .unwrap()
            .1
    };
    state.update(&mut cx, |s, _| {
        let before = install(s);
        let forgejo = tcode_core::settings::HostSettings::new(pull_request::HostKind::Forgejo);
        s.settings
            .source_control
            .hosts
            .insert("codeberg.org".into(), forgejo);
        s.name_pull_request_hosts();
        assert!(listed(s, &before).contains("without asking GitHub."));
        let after = install(s);
        let text = listed(s, &after);
        assert!(text.contains("without asking GitHub or Forgejo."), "{text}");
    });
}

use super::*;
use crate::app::test_support::*;

fn pr_launch_host(
    name: &str,
    provider: ProviderKind,
    cx: &mut TestAppContext,
) -> (TestStore, mcp_host::Host, Played, TestEntity) {
    let store = TestStore::new(name);
    let mut host = mcp_host::Host::bind().unwrap();
    let server = pull_request_mcp::start(&mut host);
    let (state, providers) = played_host(cx, &store);
    state.update(cx, |s, cx| {
        s.pump_pull_request_requests(Some(server), cx);
        let mut meta = SessionMeta::new(provider, PathBuf::from("/tmp/synthetic-checkout"), None);
        meta.id = "thread".into();
        store.upsert_meta(&meta).unwrap();
        s.sessions.push(meta);
        s.select_session("thread", cx);
    });
    state.send(cx, "thread", "fix the build");
    let played = providers.started(cx, 0);
    (store, host, played, state)
}

#[test]
fn instructions_reach_the_provider_at_launch_and_no_turn_carries_them() {
    use tcode_protocol::{InjectedChannel, InjectedInstructions};
    let mut cx = TestAppContext::default();
    let (store, _host, played, state) =
        pr_launch_host("tcode-pr-instructions", ProviderKind::ClaudeCode, &mut cx);
    let (delivery_id, text) = played.next_turn(&mut cx);
    assert_eq!(text, "fix the build");
    let linking = pull_request::linking_instructions(&pull_request::hosts_in([]));
    assert_eq!(
        played.options.instructions.as_deref(),
        Some(linking.as_str())
    );
    assert!(
        played
            .options
            .mcp_servers
            .iter()
            .any(|s| s.name == "tcode_pull_requests")
    );

    played.play([AgentEvent::TurnAccepted { delivery_id }]);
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

    played.play([AgentEvent::McpServersNotAttached]);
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
    let (_store, _host, played, _state) =
        pr_launch_host("tcode-pr-server-instructions", ProviderKind::Pi, &mut cx);
    let _ = played.next_turn(&mut cx);
    let instructions = played.options.instructions.unwrap();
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
        ProviderKind::ClaudeCode,
    ]
    .map(|provider| {
        let meta = SessionMeta::new(provider, PathBuf::from("/tmp/synthetic-checkout"), None);
        store.upsert_meta(&meta).unwrap();
        meta.id
    });
    let scripted = scripted_provider(ProviderKind::ClaudeCode);
    let mut services = crate::pipe::HostServices {
        provider_launcher: scripted.launcher.clone(),
        ..Default::default()
    };
    services.start_mcp_servers(false);
    assert_eq!(services.mcp_unavailable, None);
    let pipe = crate::pipe::tests::PipeHost::over(
        agent::test_support::TempDir::new("pr-tools"),
        (*store).clone(),
        services,
    );
    let mut disclosed: HashMap<String, tcode_protocol::InjectedTools> = HashMap::new();
    let mut disclosed_once = |id: &str, ready: &dyn Fn(&tcode_protocol::InjectedTools) -> bool| {
        loop {
            if let Some(injected) = disclosed.get(id).filter(|injected| ready(injected)) {
                break injected.clone();
            }
            let event = pipe.events.recv_blocking().unwrap();
            if let Topic::SessionStatus { session_id } = event.topic
                && let tcode_protocol::ServerEvent::SessionStatusReplaced(status) = event.event
            {
                disclosed.insert(session_id, status.injected_tools.expect("disclosed tools"));
            }
        }
    };
    let preview = preview_mcp::tool_descriptions().remove(0);
    let visualize = visualize_mcp::tool_descriptions().remove(0);
    let terminal = terminal_mcp::tool_descriptions();
    for id in &threads {
        pipe.sub(Topic::SessionStatus {
            session_id: id.clone(),
        });
        let tools = disclosed_once(id, &|_| true).tools;
        assert!(tools.contains(&preview) && tools.contains(&visualize));
        assert!(terminal.iter().all(|tool| tools.contains(tool)));
    }

    let sorted = |mut servers: Vec<String>| {
        servers.sort();
        servers
    };
    let given = |id: &str| {
        pipe.cmd(tcode_protocol::test_support::cmd::send(id, "Go"));
        let launch = scripted.launches.recv_blocking().unwrap();
        sorted(launch.mcp_servers.into_iter().map(|s| s.name).collect())
    };
    let [first, _, later, without_preview] = &threads;
    let all = [
        "tcode_control",
        "tcode_preview",
        "tcode_pull_requests",
        "tcode_terminal",
        "tcode_visualize",
    ];
    assert_eq!(given(first), all);
    let instructed = |injected: &tcode_protocol::InjectedTools| {
        let instructions = injected.instructions.iter();
        sorted(
            instructions
                .filter_map(|entry| match &entry.channel {
                    tcode_protocol::InjectedChannel::McpServer(name) => Some(name.clone()),
                    _ => None,
                })
                .collect(),
        )
    };
    let started = disclosed_once(first, &|injected| !instructed(injected).is_empty());
    assert_eq!(instructed(&started), all);
    let servers = started.servers.iter();
    assert_eq!(
        sorted(servers.map(|server| server.name.clone()).collect()),
        all
    );

    pipe.cmd(tcode_protocol::test_support::cmd::patch(
        tcode_protocol::SettingsPatch::VisualizeEnabled(false),
    ));
    for id in [first, later, without_preview] {
        let tools = disclosed_once(id, &|injected| !injected.tools.contains(&visualize)).tools;
        assert!(tools.contains(&preview) && tools.contains(&terminal[0]));
    }
    pipe.cmd(tcode_protocol::test_support::cmd::patch(
        tcode_protocol::SettingsPatch::TcodePlugin {
            id: "terminal".into(),
            enabled: Some(false),
        },
    ));
    for id in [first, later, without_preview] {
        let tools = disclosed_once(id, &|injected| !injected.tools.contains(&terminal[0])).tools;
        assert!(tools.contains(&preview));
        assert!(terminal.iter().all(|tool| !tools.contains(tool)));
    }
    assert_eq!(
        given(later),
        ["tcode_control", "tcode_preview", "tcode_pull_requests"]
    );

    pipe.cmd(tcode_protocol::test_support::cmd::patch(
        tcode_protocol::SettingsPatch::BrowserEnabled(false),
    ));
    for id in [first, later, without_preview] {
        disclosed_once(id, &|injected| !injected.tools.contains(&preview));
    }
    assert_eq!(
        given(without_preview),
        ["tcode_control", "tcode_pull_requests"]
    );
    pipe.shutdown();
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

fn pr_tools_host(
    cx: &mut TestAppContext,
    links: Vec<pull_request::ThreadPullRequestLink>,
) -> (TestStore, mcp_host::Host, TestEntity) {
    let store = TestStore::new("tcode-pr-tool-answers");
    let state = cx.new_entity(TestClientState::new((*store).clone()));
    let mut host = mcp_host::Host::bind().unwrap();
    let server = pull_request_mcp::start(&mut host);
    state.update(cx, |s, cx| {
        s.pump_pull_request_requests(Some(server), cx);
        let mut meta = SessionMeta::new(
            ProviderKind::ClaudeCode,
            PathBuf::from("/tmp/synthetic-checkout"),
            None,
        );
        meta.id = "thread".into();
        meta.pull_requests = links;
        store.upsert_meta(&meta).unwrap();
        s.pull_request_registration_for(&meta).unwrap();
        s.sessions.push(meta);
    });
    (store, host, state)
}

fn ask(
    state: &TestEntity,
    cx: &mut TestAppContext,
    operation: pull_request_mcp::Operation,
) -> serde_json::Value {
    let (reply, answer) = smol::channel::bounded(1);
    state.update(cx, |s, cx| {
        s.handle_pull_request_request(
            pull_request_mcp::BrokerRequest {
                session_id: "thread".into(),
                operation,
                reply,
            },
            cx,
        )
    });
    cx.run_until_recv(&answer).unwrap()
}

fn by_url(url: &str) -> pull_request_mcp::Target {
    pull_request_mcp::Target {
        url: Some(url.into()),
        repository: None,
        number: None,
        host: None,
    }
}

#[test]
fn an_answer_names_the_pull_request_only_when_the_call_did_not() {
    use pull_request_mcp::Operation;
    use serde_json::json;
    let mut cx = TestAppContext::default();
    let link = tcode_core::test_support::pr_link("sample/project", 7, PullRequestState::Open);
    let (_store, _host, state) = pr_tools_host(&mut cx, vec![link]);
    let url = "https://github.com/sample/project/pull/7";
    let mut ask = |operation| ask(&state, &mut cx, operation);

    assert_eq!(
        ask(Operation::Link(by_url(
            "https://github.com/Sample/Project/pull/7"
        ))),
        json!({"alreadyLinked": true})
    );
    assert_eq!(
        ask(Operation::Link(by_url(&format!("{url}/files")))),
        json!({"alreadyLinked": true, "url": url})
    );
    assert_eq!(
        ask(Operation::Watch(pull_request_mcp::Target {
            url: None,
            repository: Some("sample/project".into()),
            number: Some(7),
            host: Some("github.com".into()),
        })),
        json!({"wasWatching": false, "url": url})
    );
    assert_eq!(
        ask(Operation::Watch(by_url(url))),
        json!({"wasWatching": true})
    );
    assert_eq!(
        ask(Operation::Unwatch(by_url(url))),
        json!({"wasWatching": true})
    );
    assert_eq!(
        ask(Operation::Unwatch(by_url(url))),
        json!({"wasWatching": false})
    );
    assert_eq!(
        ask(Operation::Unlink(by_url(url))),
        json!({"wasLinked": true})
    );
}

#[test]
fn watching_while_monitoring_is_paused_says_so() {
    let mut cx = TestAppContext::default();
    let link = tcode_core::test_support::pr_link("sample/project", 7, PullRequestState::Open);
    let url = link.url.clone();
    let (_store, _host, state) = pr_tools_host(&mut cx, vec![link]);
    state.update(&mut cx, |s, _| {
        s.sessions[0].pull_request_watches_paused = true
    });
    assert_eq!(
        ask(
            &state,
            &mut cx,
            pull_request_mcp::Operation::Watch(by_url(&url))
        ),
        serde_json::json!({"wasWatching": false, "paused": true})
    );
}

#[test]
fn the_list_details_open_pull_requests_and_reduces_finished_ones_to_their_state() {
    use tcode_core::test_support::pr_link;
    let mut cx = TestAppContext::default();
    let linked = |number, state, source| pull_request::ThreadPullRequestLink {
        source,
        ..pr_link("sample/project", number, state)
    };
    let mut unread = linked(4, PullRequestState::Open, PullRequestSource::Agent);
    unread.snapshot = None;
    let (_store, _host, state) = pr_tools_host(
        &mut cx,
        vec![
            linked(1, PullRequestState::Merged, PullRequestSource::Agent),
            linked(2, PullRequestState::Closed, PullRequestSource::Manual),
            linked(3, PullRequestState::Open, PullRequestSource::Manual),
            unread,
            linked(5, PullRequestState::Open, PullRequestSource::Agent),
        ],
    );
    let open = |number: u64| {
        serde_json::json!({
            "url": format!("https://github.com/sample/project/pull/{number}"),
            "state": "open",
            "title": format!("PR #{number}"),
            "headBranch": format!("branch-{number}"),
            "baseBranch": "main",
            "isDraft": false,
        })
    };
    let mut manual = open(3);
    manual["source"] = "manual".into();
    assert_eq!(
        ask(&state, &mut cx, pull_request_mcp::Operation::List),
        serde_json::json!({"pullRequests": [
            {"url": "https://github.com/sample/project/pull/1", "state": "merged"},
            {"url": "https://github.com/sample/project/pull/2", "state": "closed"},
            manual,
            {"url": "https://github.com/sample/project/pull/4"},
            open(5),
        ]})
    );
}

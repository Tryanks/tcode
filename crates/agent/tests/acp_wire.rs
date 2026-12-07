use std::io::{BufRead as _, BufReader, Read as _, Write as _};

use agent::{
    ACP_MODE_OPTION_ID, AcpAgent, AcpLaunch, AgentEvent, EFFORT_OPTION_ID, LaunchEnv,
    McpRegistration, OptionDescriptor, OptionRole, OptionSelection, ProviderKind, SessionCommand,
    SessionOptions, SessionProcesses, start_session,
};
use serde_json::{Value, json};

const ROLE: &str = "TCODE_TEST_ACP_WIRE_ROLE";

fn main() {
    if let Ok(spec) = std::env::var(ROLE) {
        if let Some(port) = spec.strip_prefix("settings:") {
            run_fake_settings_agent(port.parse::<u16>().unwrap());
        } else {
            run_fake_wire_agent(&spec);
        }
        return;
    }
    let tests: &[(&str, fn())] = &[
        (
            "session_new_sends_http_mcp_servers_by_capability_or_agent_info",
            session_new_sends_http_mcp_servers_by_capability_or_agent_info,
        ),
        (
            "establish_applies_model_and_options_and_leaves_the_model_to_the_model_picker",
            establish_applies_model_and_options_and_leaves_the_model_to_the_model_picker,
        ),
        (
            "stale_model_at_establish_warns_and_carries_on",
            stale_model_at_establish_warns_and_carries_on,
        ),
        (
            "apply_settings_updates_model_options_and_mode_live",
            apply_settings_updates_model_options_and_mode_live,
        ),
    ];
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ignored_only = args.iter().any(|arg| arg == "--ignored");
    if args.iter().any(|arg| arg == "--list") {
        if !ignored_only {
            for (name, _) in tests {
                println!("{name}: test");
            }
        }
        return;
    }
    if ignored_only {
        return;
    }
    let exact = args.iter().any(|arg| arg == "--exact");
    let filters: Vec<&str> = args
        .iter()
        .enumerate()
        .filter(|(i, arg)| {
            !arg.starts_with('-')
                && !matches!(
                    i.checked_sub(1)
                        .and_then(|prev| args.get(prev))
                        .map(String::as_str),
                    Some("--format" | "--color" | "--test-threads")
                )
        })
        .map(|(_, arg)| arg.as_str())
        .collect();
    for (name, run) in tests {
        let selected = filters.is_empty()
            || filters.iter().any(|filter| {
                if exact {
                    *name == *filter
                } else {
                    name.contains(filter)
                }
            });
        if selected {
            run();
            println!("test {name} ... ok");
        }
    }
}

fn acp_session_options(
    id: String,
    name: String,
    role: String,
    model: Option<&str>,
    option_selections: Vec<OptionSelection>,
    mcp_servers: Vec<McpRegistration>,
    processes: &SessionProcesses,
) -> SessionOptions {
    SessionOptions {
        cwd: std::env::temp_dir(),
        model: model.map(str::to_string),
        resume: None,
        fork: None,
        binary_path: None,
        option_selections,
        mcp_servers,
        launch_env: LaunchEnv::default(),
        extra_args: Vec::new(),
        acp: Some(AcpAgent {
            id,
            name,
            launch: AcpLaunch::Binary {
                command: std::env::current_exe().unwrap(),
                args: Vec::new(),
                env: vec![(ROLE.into(), role)],
            },
        }),
        instructions: None,
        processes: processes.clone(),
        clock: Default::default(),
        worktrees: Vec::new(),
        write_journal: None,
    }
}

fn run_fake_wire_agent(spec: &str) {
    let (mode, port) = spec.split_once(':').unwrap();
    let mut stdin = std::io::stdin().lock();
    let mut stdout = std::io::stdout().lock();

    let mut line = String::new();
    stdin.read_line(&mut line).unwrap();
    let init: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(init["method"], "initialize");
    let (caps, agent_info) = match mode {
        "agy" => (
            json!({}),
            json!({ "name": "Antigravity ACP Server", "version": "1.5.13" }),
        ),
        "http" => (
            json!({ "mcpCapabilities": { "http": true } }),
            json!({ "name": "Other ACP Server", "version": "1.0.0" }),
        ),
        _ => (
            json!({}),
            json!({ "name": "Other ACP Server", "version": "1.0.0" }),
        ),
    };
    writeln!(
        stdout,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "id": init["id"],
            "result": {
                "protocolVersion": 1,
                "agentCapabilities": caps,
                "agentInfo": agent_info,
            }
        })
    )
    .unwrap();
    stdout.flush().unwrap();

    line.clear();
    stdin.read_line(&mut line).unwrap();
    let new_session: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(new_session["method"], "session/new");
    let mut report =
        std::net::TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap())).unwrap();
    serde_json::to_writer(&mut report, &new_session["params"]["mcpServers"]).unwrap();
    drop(report);

    writeln!(
        stdout,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "id": new_session["id"],
            "result": { "sessionId": "s1" }
        })
    )
    .unwrap();
    stdout.flush().unwrap();
    let _ = std::io::copy(&mut stdin, &mut std::io::sink());
}

fn session_new_sends_http_mcp_servers_by_capability_or_agent_info() {
    let registrations = vec![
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
        {"type": "http", "name": "tcode_preview", "url": "http://127.0.0.1:5321/mcp",
            "headers": [{"name": "Authorization", "value": "Bearer tok"}]},
        {"type": "http", "name": "tcode_control", "url": "http://127.0.0.1:5322/mcp",
            "headers": [{"name": "Authorization", "value": "Bearer other"}]},
    ]);

    for (mode, expected) in [
        ("plain", json!([])),
        ("agy", offered.clone()),
        ("http", offered),
    ] {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let processes = SessionProcesses::default();
        let opts = acp_session_options(
            format!("fake-{mode}"),
            format!("Fake {mode}"),
            format!("{mode}:{port}"),
            None,
            Vec::new(),
            registrations.clone(),
            &processes,
        );
        let handle = smol::block_on(start_session(ProviderKind::Acp, opts))
            .unwrap_or_else(|err| panic!("mode {mode}: {err}"));
        let (mut stream, _) = listener.accept().unwrap();
        let mut received = String::new();
        stream.read_to_string(&mut received).unwrap();
        let actual: Value = serde_json::from_str(&received).unwrap();
        assert_eq!(actual, expected, "mode {mode}");
        if mode == "plain" {
            let mut saw_not_attached = false;
            while let Ok(event) = handle.events.try_recv() {
                if matches!(event, AgentEvent::McpServersNotAttached) {
                    saw_not_attached = true;
                }
            }
            assert!(
                saw_not_attached,
                "omitting HTTP MCP servers must emit McpServersNotAttached"
            );
        }
        processes.stop();
        drop(handle);
    }
}

fn config_options_json(model: &str, effort: &str, web_search: bool) -> Value {
    json!([
        {
            "id": "selected_model",
            "name": "Model",
            "category": "model",
            "type": "select",
            "currentValue": model,
            "options": [
                { "value": "model-a", "name": "Model A" },
                { "value": "model-b", "name": "Model B" }
            ]
        },
        {
            "id": "thought_level",
            "name": "Thinking Level",
            "category": "thought_level",
            "type": "select",
            "currentValue": effort,
            "options": [
                { "value": "low", "name": "Low" },
                { "value": "high", "name": "High" }
            ]
        },
        {
            "id": "web_search",
            "name": "Web search",
            "type": "boolean",
            "currentValue": web_search
        }
    ])
}

fn run_fake_settings_agent(port: u16) {
    let mut log = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut stdin = std::io::stdin().lock();
    let mut stdout = std::io::stdout().lock();

    let mut model = "model-a".to_string();
    let mut effort = "low".to_string();
    let mut web_search = false;

    let mut line = String::new();
    loop {
        line.clear();
        if stdin.read_line(&mut line).unwrap() == 0 {
            break;
        }
        let msg: Value = serde_json::from_str(&line).unwrap();
        let method = msg["method"].as_str().unwrap_or_default();
        writeln!(
            log,
            "{}",
            json!({ "method": method, "params": msg["params"] })
        )
        .unwrap();
        log.flush().unwrap();

        let id = msg["id"].clone();
        let reply = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": 1,
                    "agentCapabilities": {}
                }
            }),
            "session/new" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "sessionId": "s1",
                    "modes": {
                        "currentModeId": "default",
                        "availableModes": [
                            { "id": "default", "name": "Default" },
                            { "id": "auto", "name": "Auto" }
                        ]
                    },
                    "configOptions": config_options_json(&model, &effort, web_search)
                }
            }),
            "session/set_config_option" => {
                let config_id = msg["params"]["configId"].as_str().unwrap_or_default();
                let value = &msg["params"]["value"];
                let error = match config_id {
                    "selected_model" => match value.as_str() {
                        Some(v @ ("model-a" | "model-b")) => {
                            model = v.to_string();
                            None
                        }
                        _ => Some("unknown model"),
                    },
                    "thought_level" => match value.as_str() {
                        Some(v @ ("low" | "high")) => {
                            effort = v.to_string();
                            None
                        }
                        _ => Some("unknown effort"),
                    },
                    "web_search" => match value.as_bool() {
                        Some(v) => {
                            web_search = v;
                            None
                        }
                        None => Some("expected boolean"),
                    },
                    _ => Some("unknown configId"),
                };
                match error {
                    Some(message) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": message }
                    }),
                    None => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "configOptions": config_options_json(&model, &effort, web_search)
                        }
                    }),
                }
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            }),
        };
        writeln!(stdout, "{reply}").unwrap();
        stdout.flush().unwrap();
    }
}

fn spawn_settings_session(
    model: Option<&str>,
    option_selections: Vec<OptionSelection>,
) -> (
    agent::SessionHandle,
    SessionProcesses,
    BufReader<std::net::TcpStream>,
) {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let processes = SessionProcesses::default();
    let opts = acp_session_options(
        "fake-settings".into(),
        "Fake Settings".into(),
        format!("settings:{port}"),
        model,
        option_selections,
        Vec::new(),
        &processes,
    );
    let start = smol::spawn(start_session(ProviderKind::Acp, opts));
    let (stream, _) = listener.accept().unwrap();
    let handle = smol::block_on(start).expect("fake ACP agent starts");
    (handle, processes, BufReader::new(stream))
}

fn read_requests(reader: &mut BufReader<std::net::TcpStream>, count: usize) -> Vec<Value> {
    let mut requests = Vec::with_capacity(count);
    let mut line = String::new();
    for _ in 0..count {
        line.clear();
        reader.read_line(&mut line).unwrap();
        requests.push(serde_json::from_str(&line).unwrap());
    }
    requests
}

fn descriptor_id(descriptor: &OptionDescriptor) -> &str {
    match descriptor {
        OptionDescriptor::Select { id, .. } | OptionDescriptor::Boolean { id, .. } => id,
    }
}

fn descriptor_role(descriptor: &OptionDescriptor) -> OptionRole {
    match descriptor {
        OptionDescriptor::Select { role, .. } | OptionDescriptor::Boolean { role, .. } => *role,
    }
}

fn establish_applies_model_and_options_and_leaves_the_model_to_the_model_picker() {
    let (handle, processes, mut wire) = spawn_settings_session(
        Some("model-b"),
        vec![
            OptionSelection {
                id: EFFORT_OPTION_ID.into(),
                value: json!("high"),
            },
            OptionSelection {
                id: "acp:cfg:web_search".into(),
                value: json!(true),
            },
            OptionSelection {
                id: ACP_MODE_OPTION_ID.into(),
                value: json!("auto"),
            },
        ],
    );

    let requests = read_requests(&mut wire, 6);
    assert_eq!(requests[0]["method"], "initialize");
    assert_eq!(requests[1]["method"], "session/new");
    assert_eq!(requests[2]["method"], "session/set_config_option");
    assert_eq!(requests[2]["params"]["configId"], "selected_model");
    assert_eq!(requests[2]["params"]["value"], "model-b");
    assert_eq!(requests[3]["method"], "session/set_config_option");
    assert_eq!(requests[3]["params"]["configId"], "thought_level");
    assert_eq!(requests[3]["params"]["value"], "high");
    assert_eq!(requests[4]["method"], "session/set_config_option");
    assert_eq!(requests[4]["params"]["configId"], "web_search");
    assert_eq!(requests[4]["params"]["value"], true);
    assert_eq!(requests[5]["method"], "session/set_mode");
    assert_eq!(requests[5]["params"]["modeId"], "auto");

    let mut session_model = None;
    let mut provider_options = None;
    while let Ok(event) = handle.events.try_recv() {
        match event {
            AgentEvent::SessionStarted { model, .. } => session_model = model,
            AgentEvent::ProviderOptions {
                descriptors,
                selections,
            } => provider_options = Some((descriptors, selections)),
            _ => {}
        }
    }
    assert_eq!(session_model.as_deref(), Some("model-b"));
    let (options, selections) = provider_options.expect("ProviderOptions emitted");
    let roles: Vec<(&str, OptionRole)> = options
        .iter()
        .map(|option| (descriptor_id(option), descriptor_role(option)))
        .collect();
    assert_eq!(
        roles,
        [
            (ACP_MODE_OPTION_ID, OptionRole::Permission),
            (EFFORT_OPTION_ID, OptionRole::Effort),
            ("acp:cfg:web_search", OptionRole::Model),
        ]
    );
    assert!(!selections.iter().any(|s| s.id == "acp:model"));
    assert_eq!(
        selections
            .iter()
            .find(|s| s.id == EFFORT_OPTION_ID)
            .map(|s| &s.value),
        Some(&json!("high"))
    );
    assert_eq!(
        selections
            .iter()
            .find(|s| s.id == "acp:cfg:web_search")
            .map(|s| &s.value),
        Some(&json!(true))
    );
    assert_eq!(
        selections
            .iter()
            .find(|s| s.id == ACP_MODE_OPTION_ID)
            .map(|s| &s.value),
        Some(&json!("auto"))
    );

    processes.stop();
    drop(handle);
}

fn stale_model_at_establish_warns_and_carries_on() {
    let (handle, processes, mut wire) = spawn_settings_session(
        Some("stale-model"),
        vec![OptionSelection {
            id: EFFORT_OPTION_ID.into(),
            value: json!("high"),
        }],
    );

    let requests = read_requests(&mut wire, 4);
    assert_eq!(requests[2]["method"], "session/set_config_option");
    assert_eq!(requests[2]["params"]["configId"], "selected_model");
    assert_eq!(requests[2]["params"]["value"], "stale-model");
    assert_eq!(requests[3]["method"], "session/set_config_option");
    assert_eq!(requests[3]["params"]["configId"], "thought_level");
    assert_eq!(requests[3]["params"]["value"], "high");

    let mut warnings = Vec::new();
    let mut session_model = None;
    while let Ok(event) = handle.events.try_recv() {
        match event {
            AgentEvent::Warning { message } => warnings.push(message),
            AgentEvent::SessionStarted { model, .. } => session_model = model,
            _ => {}
        }
    }
    assert!(
        warnings.iter().any(|w| w.contains("stale-model")),
        "expected a warning naming stale-model, got {warnings:?}"
    );
    assert_eq!(session_model.as_deref(), Some("model-a"));

    processes.stop();
    drop(handle);
}

fn apply_settings_updates_model_options_and_mode_live() {
    let (handle, processes, mut wire) = spawn_settings_session(None, Vec::new());
    let _startup = read_requests(&mut wire, 2);
    while handle.events.try_recv().is_ok() {}

    smol::block_on(async {
        handle
            .commands
            .send(SessionCommand::ApplySettings {
                model: Some("model-b".into()),
                option_selections: vec![
                    OptionSelection {
                        id: EFFORT_OPTION_ID.into(),
                        value: json!("high"),
                    },
                    OptionSelection {
                        id: ACP_MODE_OPTION_ID.into(),
                        value: json!("auto"),
                    },
                ],
            })
            .await
            .unwrap();

        let mut saw_model = None;
        let mut saw_applied = None;
        while saw_applied.is_none() {
            match handle.events.recv().await.unwrap() {
                AgentEvent::SessionModel { model } => saw_model = Some(model),
                AgentEvent::SettingsApplied { applied } => saw_applied = Some(applied),
                _ => {}
            }
        }
        assert_eq!(saw_model.as_deref(), Some("model-b"));
        assert_eq!(saw_applied, Some(true));

        let live = read_requests(&mut wire, 3);
        assert_eq!(live[0]["method"], "session/set_config_option");
        assert_eq!(live[0]["params"]["configId"], "selected_model");
        assert_eq!(live[0]["params"]["value"], "model-b");
        assert_eq!(live[1]["method"], "session/set_config_option");
        assert_eq!(live[1]["params"]["configId"], "thought_level");
        assert_eq!(live[1]["params"]["value"], "high");
        assert_eq!(live[2]["method"], "session/set_mode");
        assert_eq!(live[2]["params"]["modeId"], "auto");

        handle
            .commands
            .send(SessionCommand::ApplySettings {
                model: Some("stale-model".into()),
                option_selections: Vec::new(),
            })
            .await
            .unwrap();

        let mut saw_warning = false;
        let mut rejected = None;
        while rejected.is_none() {
            match handle.events.recv().await.unwrap() {
                AgentEvent::Warning { message } if message.contains("stale-model") => {
                    saw_warning = true;
                }
                AgentEvent::SettingsApplied { applied } => rejected = Some(applied),
                _ => {}
            }
        }
        assert!(saw_warning, "rejected live model must emit a warning");
        assert_eq!(rejected, Some(false));
    });

    processes.stop();
    drop(handle);
}

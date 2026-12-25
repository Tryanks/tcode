use std::sync::Arc;

use agent::{DualRole, McpRegistration};
use control_mcp::ThreadAccess;
use serde_json::{Value, json};
use tcode_core::{dual, notice, pull_request};

const SURFACE_VERSION: u32 = 1;
const PROPOSED_PROTOCOL_VERSION: &str = "2025-11-25";
const ONLY_VARIANT: &str = "default";

fn main() {
    let mut host = mcp_host::Host::bind().expect("a loopback port for the MCP host");
    let preview = preview_mcp::start(&mut host);
    let pull_requests = pull_request_mcp::start(&mut host);
    let control = control_mcp::start(&mut host);
    let visualize = visualize_mcp::start(&mut host);
    let computer_use = computer_use_mcp::start(&mut host);
    host.start().expect("the MCP host starts");

    let github = pull_request::hosts_in([]);
    pull_requests.hosts.set(pull_request::host_names(&github));
    let control_variants = control_variants();
    control.access.set(Arc::new(move |thread_id| {
        control_variants
            .iter()
            .find(|(variant, _)| *variant == thread_id)
            .map(|(_, access)| *access)
    }));

    let servers = [
        server(
            McpRegistration::SERVER_NAME_CONTROL,
            control_variants
                .iter()
                .map(|(name, _)| variant(name, &control.url, &control.tokens.register(name)))
                .collect(),
        ),
        server(
            McpRegistration::SERVER_NAME_PULL_REQUESTS,
            vec![variant(
                ONLY_VARIANT,
                &pull_requests.url,
                &pull_requests.tokens.register(ONLY_VARIANT),
            )],
        ),
        server(
            McpRegistration::SERVER_NAME_PREVIEW,
            vec![variant(
                ONLY_VARIANT,
                &preview.url,
                &preview.tokens.register(ONLY_VARIANT),
            )],
        ),
        server(
            McpRegistration::SERVER_NAME_VISUALIZE,
            vec![variant(
                ONLY_VARIANT,
                &visualize.url,
                &visualize.tokens.register(ONLY_VARIANT),
            )],
        ),
        server(
            McpRegistration::SERVER_NAME_COMPUTER_USE,
            vec![variant(
                ONLY_VARIANT,
                &computer_use.url,
                &computer_use.tokens.register(ONLY_VARIANT),
            )],
        ),
    ];
    let surface = json!({
        "version": SURFACE_VERSION,
        "servers": servers,
        "injected": {
            "pull_request_linking": pull_request::linking_instructions(&github),
            "subagent_report_footer": notice::CHILD_REPORT_FOOTER,
            "subagent_report_reminder": notice::CHILD_REPORT_REMINDER,
            "dual_lead_brief": dual::brief(DualRole::Lead),
            "dual_executor_brief": dual::brief(DualRole::Executor),
            "codex_preview_developer_instructions": agent::codex::PREVIEW_BROWSER_INSTRUCTIONS,
        },
    });
    println!("{surface:#}");
}

fn control_variants() -> [(&'static str, ThreadAccess); 7] {
    let default = ThreadAccess {
        enabled: true,
        title: true,
        ..ThreadAccess::none()
    };
    [
        (ONLY_VARIANT, default),
        (
            "subagent",
            ThreadAccess {
                subagent: true,
                ..default
            },
        ),
        (
            "machines",
            ThreadAccess {
                machines: true,
                ..default
            },
        ),
        (
            "model_guide",
            ThreadAccess {
                model_guide: true,
                ..default
            },
        ),
        (
            "hand_over",
            ThreadAccess {
                hand_over: true,
                ..default
            },
        ),
        (
            "title_off",
            ThreadAccess {
                title: false,
                ..default
            },
        ),
        (
            "control_off",
            ThreadAccess {
                enabled: false,
                ..default
            },
        ),
    ]
}

fn server(name: &str, variants: Vec<Value>) -> Value {
    json!({"name": name, "variants": variants})
}

fn variant(name: &str, url: &str, token: &str) -> Value {
    let (answer, session) = post(
        url,
        token,
        None,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": PROPOSED_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "mcp_surface", "version": env!("CARGO_PKG_VERSION")},
            },
        }),
    );
    let initialize = result("initialize", &answer);
    let session = session
        .as_deref()
        .zip(initialize["protocolVersion"].as_str());
    post(
        url,
        token,
        session,
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    );
    let (answer, _) = post(
        url,
        token,
        session,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    );
    let mut listed = result("tools/list", &answer);
    json!({"variant": name, "initialize": initialize, "tools": listed["tools"].take()})
}

fn post(
    url: &str,
    token: &str,
    session: Option<(&str, &str)>,
    body: Value,
) -> (String, Option<String>) {
    let mut request = ureq::post(url)
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json")
        .config()
        .proxy(None)
        .build();
    if let Some((id, protocol_version)) = session {
        request = request
            .header("Mcp-Session-Id", id)
            .header("MCP-Protocol-Version", protocol_version);
    }
    let mut response = request
        .send(body.to_string().into_bytes())
        .unwrap_or_else(|error| panic!("{url} refused {body}: {error}"));
    let session = response
        .headers()
        .get("Mcp-Session-Id")
        .and_then(|id| id.to_str().ok())
        .map(str::to_owned);
    let answer = response
        .body_mut()
        .read_to_string()
        .unwrap_or_else(|error| panic!("{url} answered {body} unreadably: {error}"));
    (answer, session)
}

fn result(method: &str, answer: &str) -> Value {
    let message = answer
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .find(|data| !data.trim().is_empty())
        .unwrap_or(answer);
    let mut reply: Value = serde_json::from_str(message)
        .unwrap_or_else(|error| panic!("{method} answered {answer:?}: {error}"));
    match reply.get_mut("result") {
        Some(result) => result.take(),
        None => panic!("{method} failed: {reply}"),
    }
}

use agent::test_support::{ev, item};
use agent::{ItemStatus, SessionCommand, SessionOptions};
use serde_json::{Value, json};
use tcode_client::machines::MACHINE_REFUSES;
use tcode_core::control::RemoteChildOp;
use tcode_protocol::{Command, EventEnvelope, MachineCaller, ServerEvent, Subscription, Topic};

use super::*;
use crate::app::test_support::rpc;
use crate::app::{ScriptedProvider, scripted_provider};
use crate::pipe::HostServices;

const LAPTOP_PROJECT: &str = "laptop-project";

struct Index {
    link: tcode_client::HostLink,
    events: smol::channel::Receiver<EventEnvelope>,
    threads: HashMap<String, SessionMeta>,
}

impl Index {
    fn of(link: tcode_client::HostLink) -> Self {
        let events = link.events();
        link.subscribe(Subscription::new(Topic::Index)).unwrap();
        Self {
            link,
            events,
            threads: HashMap::new(),
        }
    }

    fn thread(&mut self, id: &str, check: impl Fn(&SessionMeta) -> bool) -> SessionMeta {
        self.until(|t| t.get(id).is_some_and(&check));
        self.threads[id].clone()
    }

    fn show(&mut self, id: &str) {
        for topic in [
            Topic::SessionStatus {
                session_id: id.into(),
            },
            Topic::SessionEvents {
                session_id: id.into(),
            },
        ] {
            self.link.subscribe(Subscription::new(topic)).unwrap();
        }
        loop {
            let env = self.events.recv_blocking().expect("the host stopped");
            let shown = matches!((&env.topic, &env.event), (Topic::SessionEvents { session_id }, ServerEvent::SessionSnapshot { .. }) if session_id == id);
            self.apply(env);
            if shown {
                return;
            }
        }
    }

    fn until(&mut self, check: impl Fn(&HashMap<String, SessionMeta>) -> bool) {
        while !check(&self.threads) {
            let env = self.events.recv_blocking().expect("the host stopped");
            self.apply(env);
        }
    }

    fn apply(&mut self, envelope: EventEnvelope) {
        match envelope.event {
            ServerEvent::IndexSnapshot(s) => {
                self.threads = s.sessions.into_iter().map(|m| (m.id.clone(), m)).collect();
            }
            ServerEvent::IndexUpsertSession(m) => {
                self.threads.insert(m.id.clone(), *m);
            }
            ServerEvent::IndexRemoveSession { session_id } => {
                self.threads.remove(&session_id);
            }
            _ => {}
        }
    }
}

fn next_command(provider: &ScriptedProvider) -> SessionCommand {
    loop {
        match provider
            .commands
            .recv_blocking()
            .expect("the host holds the provider")
        {
            SessionCommand::ReadAccountUsage { reply } => {
                let _ = reply.try_send(Err("the played harness has no account".into()));
            }
            other => return other,
        }
    }
}

fn begin_turn(provider: &ScriptedProvider, turn_id: &str) -> String {
    loop {
        if let SessionCommand::SendTurn {
            delivery_id, text, ..
        } = next_command(provider)
        {
            play(
                provider,
                [
                    AgentEvent::TurnAccepted { delivery_id },
                    ev::turn_started(turn_id),
                ],
            );
            return text;
        }
    }
}

fn play(provider: &ScriptedProvider, events: impl IntoIterator<Item = AgentEvent>) {
    for ev in events {
        provider.events.try_send(ev).unwrap();
    }
}

fn reported(id: &str, text: &str) -> AgentEvent {
    let tool = item::tool(
        id,
        "mcp__tcode_control__report_result",
        json!({ "text": text }),
        Some("{\"ok\":true}"),
        ItemStatus::Completed,
    );
    ev::completed(tool)
}

struct Tools {
    url: String,
    token: String,
    session: Option<String>,
}

impl Tools {
    fn connect(options: &SessionOptions) -> Self {
        let reg = options
            .mcp_servers
            .iter()
            .find(|s| s.name == agent::McpRegistration::SERVER_NAME_CONTROL)
            .expect("the harness was given tcode_control");
        let (url, token) = (reg.url.clone(), reg.bearer_token.clone());
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"played-harness","version":"1"}}});
        let (_, session) = rpc(&url, &token, None, init);
        rpc(
            &url,
            &token,
            session.as_deref(),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        );
        Self {
            url,
            token,
            session,
        }
    }

    fn listed(&self) -> Vec<String> {
        let (listed, _) = rpc(
            &self.url,
            &self.token,
            self.session.as_deref(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        );
        listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    }

    fn call(&self, tool: &str, arguments: Value) -> Result<Value, String> {
        let body = json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":tool,"arguments":arguments}});
        let (reply, _) = rpc(&self.url, &self.token, self.session.as_deref(), body);
        if let Some(error) = reply.get("error") {
            return Err(error["message"].as_str().unwrap_or_default().to_owned());
        }
        let text = reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if reply["result"]["isError"] == true {
            Err(text)
        } else {
            Ok(serde_json::from_str(&text).unwrap())
        }
    }
}

struct Site {
    machine: super::real_group::Machine,
    harness: ScriptedProvider,
    index: Index,
}

fn site(dir: &super::real_group::TestDir, name: &str) -> Site {
    let harness = scripted_provider(ProviderKind::Codex);
    let mut services = HostServices {
        provider_launcher: harness.launcher.clone(),
        ..Default::default()
    };
    services.start_mcp_servers(false);
    let machine = super::real_group::Machine::start_with(&dir.0, name, services);
    let index = Index::of(machine.client.clone());
    Site {
        machine,
        harness,
        index,
    }
}

fn seed_real(dir: &super::real_group::TestDir, project: &str, thread: Option<&str>) {
    let store = tcode_services::store::SessionStore::open_at(dir.0.join("store")).unwrap();
    let root = dir.0.join(project);
    std::fs::create_dir_all(&root).unwrap();
    let mut seeded = Project::from_root(root.clone());
    seeded.id = project.into();
    store.upsert_project(&seeded).unwrap();
    if let Some(id) = thread {
        let mut meta = SessionMeta::new(ProviderKind::Codex, root, None);
        meta.id = id.into();
        meta.title = "Lead".into();
        meta.project_id = Some(project.into());
        store.upsert_meta(&meta).unwrap();
    }
}

struct Pair {
    desk: Site,
    laptop: Site,
    laptop_id: String,
    tools: Tools,
    lead_options: SessionOptions,
    _dirs: (super::real_group::TestDir, super::real_group::TestDir),
}

fn pair(tag: &str) -> Pair {
    use tcode_protocol::GroupAction;
    let desk_dir = super::real_group::TestDir::new(&format!("{tag}-desk"));
    let laptop_dir = super::real_group::TestDir::new(&format!("{tag}-laptop"));
    seed_real(&desk_dir, "desk-project", Some("lead"));
    seed_real(&laptop_dir, LAPTOP_PROJECT, Some("laptop-own"));
    let mut desk = site(&desk_dir, "Desk");
    let laptop = site(&laptop_dir, "Laptop");
    desk.machine.group(GroupAction::Create {
        name: "Home".into(),
    });
    let url = desk
        .machine
        .endpoint
        .as_ref()
        .unwrap()
        .new_invitation()
        .url();
    laptop.machine.group(GroupAction::Join {
        link: url,
        address: Some("127.0.0.1".into()),
    });
    let laptop_id = laptop.machine.id();
    desk.index.show("lead");
    let turn = Command::SendTurn {
        session_id: "lead".into(),
        text: "Work with the laptop".into(),
        attachment_paths: Vec::new(),
    };
    desk.machine.command(turn).unwrap();
    let lead_options = desk.harness.launches.recv_blocking().unwrap();
    begin_turn(&desk.harness, "lead-1");
    play(&desk.harness, [ev::turn_done("lead-1")]);
    let tools = Tools::connect(&lead_options);
    Pair {
        desk,
        laptop,
        laptop_id,
        tools,
        lead_options,
        _dirs: (desk_dir, laptop_dir),
    }
}

fn start_subagent(pair: &Pair, request_id: &str) -> Result<Value, String> {
    let args = json!({
        "machine": pair.laptop_id, "project_id": LAPTOP_PROJECT, "provider": "codex",
        "subagent": true, "title": "Check the laptop build", "message": "Build it here and report what fails.",
        "request_id": request_id,
    });
    pair.tools.call("start_thread_on_machine", args)
}

fn children(tools: &Tools) -> Vec<Value> {
    let lineage = tools
        .call("get_thread", json!({ "thread_id": "self" }))
        .unwrap()["lineage"]
        .clone();
    lineage["remote_children"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[test]
fn a_thread_started_on_another_machine_is_a_root_thread_there_once_per_request() {
    use tcode_protocol::GroupAction;
    let mut pair = pair("start");
    assert!(
        pair.tools
            .listed()
            .contains(&"start_thread_on_machine".to_owned())
    );

    let started = start_subagent(&pair, "build-1").unwrap();
    let child = started["thread_id"].as_str().unwrap().to_owned();
    assert_eq!(started["created"], true);
    assert_eq!(started["machine"]["id"], pair.laptop_id.as_str());
    assert_eq!(
        started["link"],
        format!("tcode-thread://{child}@{}", pair.laptop_id).as_str()
    );
    let there = pair.laptop.index.thread(&child, |_| true);
    assert_eq!(there.parent_session_id, None);
    let parent = there.remote_parent.clone().unwrap();
    assert_eq!(
        (parent.machine, parent.thread_id.as_str()),
        (pair.desk.machine.id(), "lead")
    );
    let by = there.started_by.clone().unwrap();
    assert_eq!(
        (by.machine, by.thread_id.as_str(), by.request_id.as_str()),
        (Some(pair.desk.machine.id()), "lead", "build-1")
    );

    let again = start_subagent(&pair, "build-1").unwrap();
    assert_eq!(
        (&again["thread_id"], &again["created"]),
        (&json!(child), &json!(false))
    );
    let listed = pair
        .tools
        .call(
            "list_threads",
            json!({ "machine": pair.laptop_id, "scope": "host" }),
        )
        .unwrap();
    let started_there = listed["threads"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["started_by"]["request_id"] == "build-1")
        .count();
    assert_eq!(started_there, 1);
    let kept = children(&pair.tools);
    assert_eq!(kept.len(), 1);
    assert_eq!(
        (&kept[0]["thread_id"], &kept[0]["state"]),
        (&json!(child), &json!("running"))
    );

    pair.laptop
        .machine
        .group(GroupAction::SetAcceptThreads(false));
    assert!(
        start_subagent(&pair, "build-2")
            .unwrap_err()
            .contains(MACHINE_REFUSES)
    );
    assert_eq!(children(&pair.tools).len(), 1);
    pair.laptop
        .machine
        .group(GroupAction::SetAcceptThreads(true));

    pair.desk
        .machine
        .command(Command::PatchSettings {
            patch: tcode_core::settings::SettingsPatch::ControlMachines(false),
        })
        .unwrap();
    let listed = Tools::connect(&pair.lead_options).listed();
    assert!(
        !listed.contains(&"start_thread_on_machine".to_owned())
            && !listed.contains(&"list_machines".to_owned())
    );
    let reconnected = Tools::connect(&pair.lead_options);
    assert!(
        reconnected
            .call("list_projects", json!({ "machine": pair.laptop_id }))
            .unwrap_err()
            .starts_with("refused")
    );
}

#[test]
fn a_report_made_while_the_lead_s_machine_is_unreachable_reaches_the_lead_when_it_returns() {
    let mut pair = pair("report");
    let child = start_subagent(&pair, "build-1").unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        begin_turn(&pair.laptop.harness, "child-1")
            .starts_with("Build it here and report what fails.")
    );
    pair.desk.machine.stop_hosting();

    play(
        &pair.laptop.harness,
        [
            reported("report-1", "Two tests fail on the laptop."),
            ev::turn_done("child-1"),
        ],
    );
    pair.laptop.index.thread(&child, |m| {
        m.expectation
            .as_ref()
            .is_some_and(|e| e.undelivered.is_some())
    });

    pair.desk.machine.start_hosting();
    let taken = begin_turn(&pair.desk.harness, "lead-2");
    assert!(taken.contains("Two tests fail on the laptop."), "{taken}");
    assert!(
        taken.contains(&format!("thread {child}@{} (", pair.laptop_id)),
        "{taken}"
    );
    pair.laptop.index.thread(&child, |m| {
        m.expectation
            .as_ref()
            .is_some_and(|e| e.undelivered.is_none())
    });
    let lead = pair.desk.index.thread("lead", |m| {
        m.remote_children
            .iter()
            .any(|k| k.report_taken.is_some() && !k.report_taken_unsent)
    });
    assert_eq!(lead.remote_children[0].state, RemoteChildState::Reported);
}

#[test]
fn a_machine_is_refused_what_lies_outside_what_machines_may_ask() {
    let pair = pair("refused");
    let caller = || MachineCaller {
        thread_id: "lead".into(),
        title: "Lead".into(),
        request_id: None,
    };
    for (tool, args) in [
        ("delete_threads", json!({ "thread_ids": ["laptop-own"] })),
        ("git", json!({ "thread_id": "laptop-own", "op": "push" })),
        (
            "respond_approval",
            json!({ "thread_id": "laptop-own", "cancel": true }),
        ),
    ] {
        let req = MachineRequest::Control {
            caller: caller(),
            tool: tool.into(),
            args,
        };
        let answer = smol::block_on(pair.desk.machine.link.call(&pair.laptop_id, req));
        assert_eq!(
            answer.map_err(|e| e.code),
            Err("refused".to_owned()),
            "{tool}"
        );
    }

    let child = start_subagent(&pair, "build-1").unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    let on_laptop = |tool: &str, mut args: Value| {
        args["machine"] = pair.laptop_id.as_str().into();
        pair.tools.call(tool, args)
    };
    let item = |answer: Value| {
        let r = &answer["results"][0];
        (
            r["outcome"].as_str().unwrap().to_owned(),
            r["reason"].as_str().map(str::to_owned),
        )
    };
    for (tool, args) in [
        ("get_thread", json!({ "thread_id": "laptop-own" })),
        ("outline", json!({ "thread_id": "laptop-own" })),
        (
            "respond_input",
            json!({ "thread_id": "laptop-own", "answers": {} }),
        ),
    ] {
        assert!(
            on_laptop(tool, args)
                .unwrap_err()
                .contains("unknown thread"),
            "{tool}"
        );
    }
    let message = |t: &str| json!({ "thread_ids": [t], "text": "Status?", "mode": "queue" });
    let interrupt = |t: &str| json!({ "changes": [{ "thread_id": t, "op": "interrupt" }] });
    for (tool, args) in [
        ("send_message", message("laptop-own")),
        ("control_thread", interrupt("laptop-own")),
    ] {
        assert_eq!(
            item(on_laptop(tool, args).unwrap()),
            ("skipped".into(), Some("unknown_thread".into())),
            "{tool}"
        );
    }
    let listed: Vec<_> = on_laptop("list_threads", json!({ "scope": "host" })).unwrap()["threads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(listed, std::slice::from_ref(&child));

    on_laptop("get_thread", json!({ "thread_id": child })).unwrap();
    on_laptop("outline", json!({ "thread_id": child })).unwrap();
    assert_eq!(
        item(on_laptop("send_message", message(&child)).unwrap()).0,
        "applied"
    );
    assert_eq!(
        item(on_laptop("control_thread", interrupt(&child)).unwrap()).0,
        "applied"
    );
}

#[test]
fn a_cancel_issued_while_the_machine_is_unreachable_reaches_it_when_it_returns() {
    let mut pair = pair("cancel");
    let child = start_subagent(&pair, "build-1").unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    pair.laptop.machine.stop_hosting();

    let args =
        json!({ "machine": pair.laptop_id, "changes": [{ "thread_id": child, "op": "cancel" }] });
    let cancelled = pair.tools.call("control_thread", args).unwrap();
    assert_eq!(cancelled["results"][0]["outcome"], "applied");
    assert!(
        cancelled["results"][0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("queued")
    );
    assert_eq!(children(&pair.tools)[0]["pending"], "cancel");

    pair.laptop.machine.start_hosting();
    pair.laptop
        .index
        .thread(&child, |m| m.cancelled_at.is_some());
    pair.desk.index.thread("lead", |m| {
        m.remote_children
            .iter()
            .any(|k| k.state == RemoteChildState::Cancelled && k.pending.is_none())
    });
}

#[test]
fn a_client_reaches_a_subagent_on_another_machine_through_its_lead_s_host() {
    let mut pair = pair("client-op");
    let child = start_subagent(&pair, "build-1").unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    let laptop_id = pair.laptop_id.clone();
    let op = |t: &str, op| Command::ControlRemoteChild {
        session_id: "lead".into(),
        machine: laptop_id.clone(),
        thread_id: t.into(),
        op,
    };
    assert_eq!(
        pair.desk
            .machine
            .command(op("laptop-own", RemoteChildOp::Cancel))
            .map_err(|e| e.code),
        Err("not_a_remote_child".to_owned())
    );

    pair.desk
        .machine
        .command(op(&child, RemoteChildOp::Interrupt))
        .unwrap();
    while !matches!(
        next_command(&pair.laptop.harness),
        SessionCommand::Interrupt
    ) {}

    pair.desk
        .machine
        .command(op(&child, RemoteChildOp::Cancel))
        .unwrap();
    pair.laptop
        .index
        .thread(&child, |m| m.cancelled_at.is_some());
    pair.desk.index.thread("lead", |m| {
        m.remote_children
            .first()
            .is_some_and(|k| k.state == RemoteChildState::Cancelled && k.pending.is_none())
    });
}

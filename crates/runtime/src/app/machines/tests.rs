use agent::test_support::ev;
use agent::{SessionCommand, SessionOptions};
use serde_json::{Value, json};
use tcode_client::machines::MACHINE_REFUSES;
use tcode_core::control::RemoteChildOp;
use tcode_protocol::{
    Command, EventEnvelope, GroupAction, Hidden, HostingAction, Inbound, ServerEvent, Subscription,
    Topic,
};

use super::*;
use crate::app::test_support::McpClient;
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

pub(super) fn begin_turn(provider: &ScriptedProvider, turn_id: &str) -> String {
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

pub(super) fn play(provider: &ScriptedProvider, events: impl IntoIterator<Item = AgentEvent>) {
    for ev in events {
        provider.events.try_send(ev).unwrap();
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
    tools: McpClient,
    lead_options: SessionOptions,
    dirs: (super::real_group::TestDir, super::real_group::TestDir),
}

fn pair(tag: &str) -> Pair {
    let desk_dir = super::real_group::TestDir::new(&format!("{tag}-desk"));
    let laptop_dir = super::real_group::TestDir::new(&format!("{tag}-laptop"));
    seed_real(&desk_dir, "desk-project", Some("lead"));
    seed_real(&laptop_dir, LAPTOP_PROJECT, Some("laptop-own"));
    let mut desk = site(&desk_dir, "Desk");
    let laptop = site(&laptop_dir, "Laptop");
    super::real_group::pair_group(&desk.machine, &laptop.machine);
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
    let tools =
        McpClient::connect_server(&lead_options, agent::McpRegistration::SERVER_NAME_CONTROL);
    Pair {
        desk,
        laptop,
        laptop_id,
        tools,
        lead_options,
        dirs: (desk_dir, laptop_dir),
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

fn children(tools: &McpClient) -> Vec<Value> {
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

    pair.desk
        .machine
        .command(Command::PatchSettings {
            patch: tcode_core::settings::SettingsPatch::ControlMachines(false),
        })
        .unwrap();
    let listed = McpClient::connect_server(
        &pair.lead_options,
        agent::McpRegistration::SERVER_NAME_CONTROL,
    )
    .listed();
    assert!(
        !listed.contains(&"start_thread_on_machine".to_owned())
            && !listed.contains(&"list_machines".to_owned())
    );
    let reconnected = McpClient::connect_server(
        &pair.lead_options,
        agent::McpRegistration::SERVER_NAME_CONTROL,
    );
    assert!(
        reconnected
            .call("list_projects", json!({ "machine": pair.laptop_id }))
            .unwrap_err()
            .starts_with("refused")
    );
}

fn on_machine(pair: &Pair, tool: &str, mut args: Value) -> Result<Value, String> {
    args["machine"] = pair.laptop_id.as_str().into();
    pair.tools.call(tool, args)
}

fn item(answer: Value) -> (String, String) {
    let result = &answer["results"][0];
    (
        result["outcome"].as_str().unwrap().to_owned(),
        result["reason"].as_str().unwrap_or_default().to_owned(),
    )
}

#[test]
fn a_thread_of_another_machine_the_user_names_is_read_there() {
    let pair = pair("named");
    let thread = on_machine(&pair, "get_thread", json!({ "thread_id": "laptop-own" })).unwrap();
    assert_eq!(
        (&thread["id"], &thread["machine"]["id"]),
        (&json!("laptop-own"), &json!(pair.laptop_id))
    );
    on_machine(&pair, "outline", json!({ "thread_id": "laptop-own" })).unwrap();
    let pinned = on_machine(
        &pair,
        "update_threads",
        json!({ "changes": [{ "thread_id": "laptop-own", "op": "pin" }] }),
    )
    .unwrap();
    assert_eq!(item(pinned).0, "applied");
}

#[test]
fn each_inbound_level_bounds_what_another_machine_s_threads_may_do_there() {
    let pair = pair("inbound");
    let child = start_subagent(&pair, "build-1").unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    let set = |inbound| pair.laptop.machine.group(GroupAction::SetInbound(inbound));
    let refused = |answer: Result<Value, String>| answer.unwrap_err().contains(MACHINE_REFUSES);
    let message = |t: &str| json!({ "thread_ids": [t], "text": "Status?", "mode": "queue" });
    let change = |op: Value| json!({ "changes": [{ "thread_id": child, "op": op }] });

    set(Inbound::ReadOnly);
    on_machine(&pair, "get_thread", json!({ "thread_id": "laptop-own" })).unwrap();
    assert!(refused(on_machine(&pair, "send_message", message(&child))));
    assert!(refused(start_subagent(&pair, "build-2")));

    set(Inbound::Dispatch);
    let listed: Vec<Value> = on_machine(&pair, "list_threads", json!({})).unwrap()["threads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].clone())
        .collect();
    assert_eq!(listed, [json!(child)]);
    let projects = on_machine(&pair, "list_projects", json!({})).unwrap();
    let counted = projects["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == LAPTOP_PROJECT)
        .unwrap()["threads"]["active"]
        .clone();
    assert_eq!(counted, 1);
    assert!(refused(on_machine(
        &pair,
        "get_thread",
        json!({ "thread_id": "laptop-own" })
    )));
    let (outcome, reason) =
        item(on_machine(&pair, "control_thread", change(json!("fork"))).unwrap());
    assert_eq!(outcome, "skipped");
    assert!(reason.starts_with(MACHINE_REFUSES));
    assert_eq!(
        item(on_machine(&pair, "control_thread", change(json!("interrupt"))).unwrap()).0,
        "applied"
    );

    set(Inbound::Off);
    assert!(refused(on_machine(&pair, "list_projects", json!({}))));
}

#[test]
fn a_machine_invisible_to_the_group_is_not_among_the_machines_a_thread_lists() {
    let pair = pair("invisible");
    let listed = || {
        pair.tools.call("list_machines", json!({})).unwrap()["machines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == pair.laptop_id.as_str())
    };
    let desk_sees = |hidden: Hidden| {
        let desk = pair.desk.machine.endpoint.as_ref().unwrap();
        let changes = desk.hosting_events();
        let seen = || {
            desk.hosting(HostingAction::State)
                .unwrap()
                .group
                .is_some_and(|group| {
                    group
                        .machines
                        .iter()
                        .any(|m| m.id == pair.laptop_id && m.hidden == Some(hidden))
                })
        };
        while !seen() {
            changes.recv_blocking().expect("the desk stopped hosting");
        }
    };

    pair.laptop.machine.group(GroupAction::SetListed(false));
    desk_sees(Hidden::FromDevices);
    assert!(listed());

    pair.laptop.machine.group(GroupAction::SetInvisible(true));
    desk_sees(Hidden::FromGroup);
    assert!(!listed());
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

#[test]
fn a_message_to_another_machine_is_delivered_now_with_its_attachments_and_names_the_machine() {
    let pair = pair("send-now");
    let child = start_subagent(&pair, "build-1").unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    let shot = tcode_services::user_files::attachment_dir(&pair.dirs.0.0.join("store"), "lead")
        .join("shot.png");
    std::fs::create_dir_all(shot.parent().unwrap()).unwrap();
    std::fs::write(&shot, b"not really a png").unwrap();
    let answer = pair
        .tools
        .call(
            "send_message",
            json!({
                "machine": pair.laptop_id, "thread_ids": [child], "text": "Status?",
                "attachments": [shot],
            }),
        )
        .unwrap();
    let result = &answer["results"][0];
    assert_eq!(
        (&result["delivery"], &result["machine"]),
        (&json!("steering"), &json!(pair.laptop_id))
    );
    let kept_in = tcode_services::user_files::attachment_dir(&pair.dirs.1.0.join("store"), &child);
    loop {
        if let SessionCommand::Steer {
            text, attachments, ..
        } = next_command(&pair.laptop.harness)
        {
            assert_eq!(text, "Status?");
            let [attachment] = attachments.as_slice() else {
                panic!("one attachment was sent, not {attachments:?}");
            };
            let kept = std::path::PathBuf::from(attachment.source_path.clone().unwrap());
            assert!(kept.starts_with(&kept_in));
            assert_eq!(std::fs::read(kept).unwrap(), b"not really a png");
            break;
        }
    }
}

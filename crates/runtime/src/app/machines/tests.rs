use agent::test_support::ev;
use agent::{SessionCommand, SessionOptions};
use serde_json::{Value, json};
use tcode_client::machines::MACHINE_REFUSES;
use tcode_core::control::{RemoteChild, RemoteChildOp};
use tcode_protocol::{
    Command, EventEnvelope, GroupAction, Hidden, HostingAction, Inbound, MachineCaller,
    ServerEvent, SessionStatus, Subscription, Topic,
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
    assert_eq!(started.get("created"), None);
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
    assert_eq!(pinned["applied"], 1);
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
fn a_machine_that_takes_no_updates_from_elsewhere_still_takes_them_from_its_own_interface() {
    use tcode_client::attachment::AttachmentPolicy;
    let pair = pair("updates");
    let ask = |policy| {
        let connection = pair
            .laptop
            .machine
            .mux
            .attach(tcode_protocol::Principal::Full, policy);
        let client = tcode_client::HostLink::new(connection.to_host, connection.from_host);
        let pump = client.clone();
        smol::spawn(async move { pump.pump().await }).detach();
        let request = tcode_protocol::UpdateRequest {
            version: "9.9.9".into(),
            when: String::new(),
        };
        let asked = smol::block_on(client.query(tcode_protocol::Query::UpdateTo(request)));
        client.close();
        asked.map(drop).map_err(|error| error.code)
    };
    assert_eq!(ask(AttachmentPolicy::network()), Ok(()));

    pair.laptop
        .machine
        .group(GroupAction::SetAcceptUpdates(false));
    assert_eq!(ask(AttachmentPolicy::network()), Err("updates_off".into()));
    assert_eq!(ask(AttachmentPolicy::own_interface()), Ok(()));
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

impl Index {
    fn status(&mut self, id: &str, check: impl Fn(&SessionStatus) -> bool) {
        self.link
            .subscribe(Subscription::new(Topic::SessionStatus {
                session_id: id.into(),
            }))
            .unwrap();
        loop {
            let env = self.events.recv_blocking().expect("the host stopped");
            if let (Topic::SessionStatus { session_id }, ServerEvent::SessionStatusReplaced(s)) =
                (&env.topic, &env.event)
                && session_id == id
                && check(s)
            {
                return;
            }
            self.apply(env);
        }
    }
}

fn lead_is_told(harness: &ScriptedProvider, wanted: &[&str]) {
    let mut told = String::new();
    let mut turns = 0;
    while !wanted.iter().all(|w| told.contains(w)) {
        match next_command(harness) {
            SessionCommand::SendTurn {
                delivery_id, text, ..
            } => {
                turns += 1;
                let turn = format!("told-{turns}");
                play(
                    harness,
                    [
                        AgentEvent::TurnAccepted { delivery_id },
                        ev::turn_started(&turn),
                        ev::turn_done(&turn),
                    ],
                );
                told.push_str(&text);
            }
            SessionCommand::Steer { text, .. } => told.push_str(&text),
            _ => {}
        }
    }
}

fn remote_child(index: &mut Index, check: impl Fn(&RemoteChild) -> bool) -> RemoteChild {
    index
        .thread("lead", |m| m.remote_children.first().is_some_and(&check))
        .remote_children[0]
        .clone()
}

#[test]
fn a_question_an_approval_and_a_deletion_reach_a_lead_that_was_away_across_a_restart() {
    let Pair {
        mut desk,
        mut laptop,
        tools,
        dirs,
        ..
    } = pair("asks");
    let started = tools.call(
        "start_thread_on_machine",
        json!({
            "machine": laptop.machine.id(), "project_id": LAPTOP_PROJECT, "provider": "codex",
            "subagent": true, "title": "Check the laptop build", "message": "Build it.",
            "request_id": "build-1",
        }),
    );
    let child = started.unwrap()["thread_id"].as_str().unwrap().to_owned();
    begin_turn(&laptop.harness, "child-1");
    desk.machine.stop_hosting();

    play(
        &laptop.harness,
        [
            ev::approval(
                "approve-1",
                "make",
                &[("allow", "Allow", agent::ApprovalOptionKind::AllowOnce)],
            ),
            ev::ask("question-1", None, agent::UserInputDelivery::Async),
        ],
    );
    laptop.index.status(&child, |s| {
        s.pending_user_input.is_some() && !s.pending_approvals.is_empty()
    });
    laptop
        .machine
        .command(Command::DeleteSession {
            session_id: child.clone(),
            remove_worktree: false,
        })
        .unwrap();
    laptop.index.until(|t| !t.contains_key(&child));
    drop(laptop);

    desk.machine.start_hosting();
    let _laptop = site(&dirs.1, "Laptop");
    lead_is_told(&desk.harness, &["approve-1", "question-1"]);
    remote_child(&mut desk.index, |k| k.state == RemoteChildState::Cancelled);
}

#[test]
fn an_interrupt_that_arrives_after_its_turn_ended_does_not_stop_a_later_turn() {
    let mut pair = pair("late-interrupt");
    let child = start_subagent(&pair, "build-1").unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    remote_child(&mut pair.desk.index, |k| k.turn.is_some());
    pair.laptop.machine.stop_hosting();

    let args = json!({ "machine": pair.laptop_id, "changes": [{ "thread_id": child, "op": "interrupt" }] });
    let interrupted = pair.tools.call("control_thread", args).unwrap();
    assert!(
        interrupted["results"][0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("queued")
    );
    remote_child(&mut pair.desk.index, |k| {
        k.pending == Some(RemoteChildOp::Interrupt)
    });

    play(&pair.laptop.harness, [ev::turn_done("child-1")]);
    pair.laptop
        .machine
        .command(Command::SendTurn {
            session_id: child.clone(),
            text: "Go on".into(),
            attachment_paths: Vec::new(),
        })
        .unwrap();
    begin_turn(&pair.laptop.harness, "child-2");
    pair.laptop.machine.start_hosting();

    remote_child(&mut pair.desk.index, |k| k.pending.is_none());
    while let Ok(command) = pair.laptop.harness.commands.try_recv() {
        assert!(
            !matches!(command, SessionCommand::Interrupt),
            "the late interrupt stopped the later turn"
        );
    }
}

#[test]
fn a_report_reaches_a_lead_that_lost_the_receipt_of_its_dispatch() {
    let mut pair = pair("lost-receipt");
    let caller = MachineCaller {
        thread_id: "lead".into(),
        title: "Lead".into(),
        request_id: Some("build-1".into()),
    };
    let args = json!({
        "project_id": LAPTOP_PROJECT, "provider": "codex", "subagent": true,
        "title": "Check the laptop build", "message": "Build it.", "request_id": "build-1",
    });
    let reached = MachineRequest::Control {
        caller,
        tool: "start_thread".into(),
        args,
    };
    let Ok(MachineResponse::Control(started)) =
        smol::block_on(pair.desk.machine.link.call(&pair.laptop_id, reached, None))
    else {
        panic!("the laptop did not start the thread");
    };
    let child = started["thread_id"].as_str().unwrap().to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    pair.laptop.machine.stop_hosting();

    let lost = start_subagent(&pair, "build-1").unwrap_err();
    assert!(lost.contains("unreachable"), "{lost}");
    assert!(children(&pair.tools).is_empty());
    play(
        &pair.laptop.harness,
        [ev::turn_end("child-1", agent::TurnStatus::Failed)],
    );
    pair.laptop.machine.start_hosting();

    lead_is_told(&pair.desk.harness, &[child.as_str()]);
    let kept = remote_child(&mut pair.desk.index, |k| {
        k.thread_id == child && k.state == RemoteChildState::Failed
    });
    assert_eq!(
        (kept.machine, kept.request_id.as_str()),
        (pair.laptop_id.clone(), "build-1")
    );
}

#[test]
fn a_report_and_a_watch_firing_reach_the_lead_after_their_thread_is_deleted() {
    let mut pair = pair("deleted-owed");
    let caller = MachineCaller {
        thread_id: "lead".into(),
        title: "Lead".into(),
        request_id: Some("build-1".into()),
    };
    let args = json!({
        "project_id": LAPTOP_PROJECT, "provider": "codex", "subagent": true,
        "title": "Check the laptop build", "message": "Build it.", "request_id": "build-1",
    });
    let reached = MachineRequest::Control {
        caller,
        tool: "start_thread".into(),
        args,
    };
    let Ok(MachineResponse::Control(started)) =
        smol::block_on(pair.desk.machine.link.call(&pair.laptop_id, reached, None))
    else {
        panic!("the laptop did not start the thread");
    };
    let child = started["thread_id"].as_str().unwrap().to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    let watch = json!({ "thread_ids": [child], "events": ["turn_completed"] });
    let watched = on_machine(&pair, "notify_when", watch).unwrap();
    assert!(
        watched["id"].is_string() && watched.get("skipped").is_none(),
        "{watched}"
    );
    pair.laptop.machine.stop_hosting();

    let lost = start_subagent(&pair, "build-1").unwrap_err();
    assert!(lost.contains("unreachable"), "{lost}");
    play(
        &pair.laptop.harness,
        [ev::turn_end("child-1", agent::TurnStatus::Failed)],
    );
    pair.laptop.index.thread(&child, |m| {
        m.expectation
            .as_ref()
            .is_some_and(|e| e.undelivered.is_some())
    });
    pair.laptop
        .machine
        .command(Command::DeleteSession {
            session_id: child.clone(),
            remove_worktree: false,
        })
        .unwrap();
    pair.laptop.index.until(|t| !t.contains_key(&child));
    pair.laptop.machine.start_hosting();

    lead_is_told(&pair.desk.harness, &["the turn failed", "turn_completed"]);
    let kept = remote_child(&mut pair.desk.index, |k| {
        k.thread_id == child && k.state == RemoteChildState::Failed
    });
    assert_eq!(kept.request_id, "build-1");
}

#[test]
fn a_report_reaches_its_lead_after_the_project_moves_to_a_third_machine() {
    let mut pair = pair("third");
    let box_dir = super::real_group::TestDir::new("third-box");
    let mut boxed = site(&box_dir, "Box");
    let invitation = pair
        .desk
        .machine
        .endpoint
        .as_ref()
        .unwrap()
        .new_invitation()
        .url();
    boxed.machine.group(tcode_protocol::GroupAction::Join {
        link: invitation,
        address: Some("127.0.0.1".into()),
        access: None,
    });
    boxed
        .machine
        .group(tcode_protocol::GroupAction::SetAcceptProjects(true));
    let box_id = boxed.machine.id();
    while !smol::block_on(pair.laptop.machine.link.machines(false, None))
        .unwrap()
        .iter()
        .any(|m| m.id == box_id)
    {}

    let child = start_subagent(&pair, "build-1").unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    pair.desk.machine.stop_hosting();
    play(
        &pair.laptop.harness,
        [ev::turn_end("child-1", agent::TurnStatus::Failed)],
    );
    pair.laptop.index.thread(&child, |m| {
        m.expectation
            .as_ref()
            .is_some_and(|e| e.undelivered.is_some())
    });

    let root = box_dir.0.join(LAPTOP_PROJECT);
    pair.laptop
        .machine
        .command(Command::MoveProject {
            project_id: LAPTOP_PROJECT.into(),
            machine: box_id.clone(),
            root: root.display().to_string(),
            include_ignored: false,
        })
        .unwrap();
    boxed.index.thread(&child, |m| m.remote_parent.is_some());

    pair.desk.machine.start_hosting();
    boxed.machine.stop_hosting();
    boxed.machine.start_hosting();
    lead_is_told(&pair.desk.harness, &[child.as_str()]);
    remote_child(&mut pair.desk.index, |k| k.machine == box_id);
}

#[test]
fn a_shared_space_member_s_batch_settle_leaves_subagents_on_other_machines_alone() {
    let mut pair = pair("space-settle");
    let child = start_subagent(&pair, "build-1").unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    play(
        &pair.laptop.harness,
        [ev::turn_end("child-1", agent::TurnStatus::Failed)],
    );
    lead_is_told(&pair.desk.harness, &[child.as_str()]);
    remote_child(&mut pair.desk.index, |k| {
        k.state == RemoteChildState::Failed
    });

    let member = pair.desk.machine.mux.attach(
        tcode_protocol::Principal::Space {
            policy_revision: 1,
            space_id: "space-a".into(),
            space_name: "Team A".into(),
            project_ids: vec!["desk-project".into()],
            device_id: "member".into(),
            device_name: "Member".into(),
            policy: tcode_protocol::SpacePolicy::unrestricted(),
        },
        tcode_client::attachment::AttachmentPolicy::LOCAL,
    );
    let member = tcode_client::HostLink::new(member.to_host, member.from_host);
    let pump = member.clone();
    smol::spawn(async move { pump.pump().await }).detach();
    let settle = || Command::SettleChildren {
        session_id: "lead".into(),
    };
    member.command_blocking(settle()).unwrap();
    let kept = &children(&pair.tools)[0];
    assert_eq!(
        (&kept["state"], &kept["pending"]),
        (&json!("failed"), &Value::Null)
    );

    pair.desk.machine.command(settle()).unwrap();
    pair.laptop.index.thread(&child, |m| m.settled_at.is_some());
    remote_child(&mut pair.desk.index, |k| {
        k.state == RemoteChildState::Settled && k.pending.is_none()
    });
}

#[test]
fn a_third_machine_cannot_act_on_a_subagent_another_machine_started() {
    let pair = pair("third-op");
    let child = start_subagent(&pair, "build-1").unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    let other_dir = super::real_group::TestDir::new("third-op-other");
    let other = super::real_group::Machine::start(&other_dir.0, "Other");
    let invitation = pair
        .desk
        .machine
        .endpoint
        .as_ref()
        .unwrap()
        .new_invitation()
        .url();
    other.group(GroupAction::Join {
        link: invitation,
        address: Some("127.0.0.1".into()),
        access: None,
    });
    let other_id = other.id();
    while !smol::block_on(pair.laptop.machine.link.machines(false, None))
        .unwrap()
        .iter()
        .any(|m| m.id == other_id)
    {}

    let cancel = MachineRequest::ChildOp {
        id: "op-1".into(),
        thread_id: child.clone(),
        lead_thread_id: "lead".into(),
        op: tcode_core::control::OwedOp::Cancel { turn: None },
    };
    let answer = smol::block_on(other.link.call(&pair.laptop_id, cancel, None));
    assert!(
        !matches!(answer, Ok(MachineResponse::Done)),
        "another machine cancelled the desk's subagent: {answer:?}"
    );
}

#[test]
fn dispatch_only_lets_a_machine_steer_an_ordinary_thread_it_started_but_not_fork_it() {
    let pair = pair("dispatch-ordinary");
    let args = json!({
        "machine": pair.laptop_id, "project_id": LAPTOP_PROJECT, "provider": "codex",
        "message": "Build it here.", "request_id": "ordinary-1",
    });
    let started = pair.tools.call("start_thread_on_machine", args).unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    begin_turn(&pair.laptop.harness, "ordinary-1");
    let set = |inbound| pair.laptop.machine.group(GroupAction::SetInbound(inbound));
    let change = |op: &str| json!({ "changes": [{ "thread_id": started, "op": op }] });

    set(Inbound::ReadOnly);
    let refused = on_machine(&pair, "control_thread", change("interrupt")).unwrap_err();
    assert!(refused.contains(MACHINE_REFUSES), "{refused}");

    set(Inbound::Dispatch);
    let (outcome, reason) = item(on_machine(&pair, "control_thread", change("fork")).unwrap());
    assert_eq!(outcome, "skipped");
    assert!(reason.starts_with(MACHINE_REFUSES), "{reason}");
    assert_eq!(
        item(on_machine(&pair, "control_thread", change("interrupt")).unwrap()).0,
        "applied"
    );
}

#[test]
fn what_a_lead_owes_its_subagent_passes_an_inbound_that_is_off_item_by_item() {
    let mut pair = pair("owed-off");
    let child = start_subagent(&pair, "build-1").unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    pair.laptop
        .machine
        .group(GroupAction::SetInbound(Inbound::Off));

    let mixed = on_machine(
        &pair,
        "control_thread",
        json!({ "changes": [
            { "thread_id": child, "op": "interrupt" },
            { "thread_id": "laptop-own", "op": "compact" },
        ] }),
    )
    .unwrap();
    let results = mixed["results"].as_array().unwrap();
    assert_eq!(
        (&results[0]["outcome"], &results[1]["outcome"]),
        (&json!("applied"), &json!("failed"))
    );
    assert!(
        results[1]["reason"]
            .as_str()
            .unwrap()
            .contains(MACHINE_REFUSES)
    );
    while !matches!(
        next_command(&pair.laptop.harness),
        SessionCommand::Interrupt
    ) {}

    play(
        &pair.laptop.harness,
        [ev::turn_end("child-1", agent::TurnStatus::Failed)],
    );
    lead_is_told(&pair.desk.harness, &[child.as_str()]);
    remote_child(&mut pair.desk.index, |k| {
        k.state == RemoteChildState::Failed
    });
    let settled = on_machine(
        &pair,
        "update_threads",
        json!({ "changes": [{ "thread_id": child, "op": "settle" }] }),
    )
    .unwrap();
    assert_eq!(
        (&settled["applied"], settled.get("others")),
        (&json!(1), None)
    );
    pair.laptop.index.thread(&child, |m| m.settled_at.is_some());
}

#[test]
fn an_answer_the_subagent_s_machine_refuses_is_refused_not_kept_to_send_again() {
    let mut pair = pair("answer-refused");
    let child = start_subagent(&pair, "build-1").unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    play(
        &pair.laptop.harness,
        [ev::approval(
            "approve-1",
            "make",
            &[("allow", "Allow", agent::ApprovalOptionKind::AllowOnce)],
        )],
    );
    pair.laptop
        .index
        .status(&child, |s| !s.pending_approvals.is_empty());

    let answer = on_machine(
        &pair,
        "respond_approval",
        json!({ "thread_id": child, "approval_id": "approve-1", "option": "never-offered" }),
    );
    assert!(
        answer.as_ref().unwrap_err().starts_with("refused"),
        "{answer:?}"
    );
    assert_eq!(children(&pair.tools)[0]["pending"], Value::Null);
}

#[test]
fn an_interrupt_retried_with_its_request_id_does_not_stop_a_turn_begun_after_it() {
    let mut pair = pair("retried-interrupt");
    let child = start_subagent(&pair, "build-1").unwrap()["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    begin_turn(&pair.laptop.harness, "child-1");
    remote_child(&mut pair.desk.index, |k| k.turn.is_some());
    let args = json!({ "machine": pair.laptop_id, "request_id": "stop-1",
        "changes": [{ "thread_id": child, "op": "interrupt" }] });

    let first = pair.tools.call("control_thread", args.clone()).unwrap();
    assert_eq!(item(first.clone()), ("applied".to_owned(), String::new()));
    while !matches!(
        next_command(&pair.laptop.harness),
        SessionCommand::Interrupt
    ) {}
    play(
        &pair.laptop.harness,
        [ev::turn_end("child-1", agent::TurnStatus::Interrupted)],
    );
    pair.laptop
        .machine
        .command(Command::SendTurn {
            session_id: child.clone(),
            text: "Go on".into(),
            attachment_paths: Vec::new(),
        })
        .unwrap();
    begin_turn(&pair.laptop.harness, "child-2");
    remote_child(&mut pair.desk.index, |k| {
        k.turn.as_ref().is_some_and(|turn| turn.index == 1)
    });

    let again = pair.tools.call("control_thread", args).unwrap();
    assert_eq!(again, first);
    while let Ok(command) = pair.laptop.harness.commands.try_recv() {
        assert!(
            !matches!(command, SessionCommand::Interrupt),
            "the retried interrupt stopped the later turn"
        );
    }
}

#[test]
fn a_cancel_reaches_a_subagent_in_a_later_turn_after_its_machine_restarted() {
    let Pair {
        desk: mut desk_site,
        laptop,
        laptop_id,
        tools,
        dirs,
        ..
    } = pair("cold-cancel");
    let started = tools.call(
        "start_thread_on_machine",
        json!({
            "machine": laptop_id, "project_id": LAPTOP_PROJECT, "provider": "codex",
            "subagent": true, "title": "Check the laptop build", "message": "Build it.",
            "request_id": "build-1",
        }),
    );
    let child = started.unwrap()["thread_id"].as_str().unwrap().to_owned();
    begin_turn(&laptop.harness, "child-1");
    play(
        &laptop.harness,
        [ev::turn_end("child-1", agent::TurnStatus::Failed)],
    );
    lead_is_told(&desk_site.harness, &[child.as_str()]);
    laptop
        .machine
        .command(Command::SendTurn {
            session_id: child.clone(),
            text: "Go on".into(),
            attachment_paths: Vec::new(),
        })
        .unwrap();
    begin_turn(&laptop.harness, "child-2");
    remote_child(&mut desk_site.index, |k| {
        k.turn.as_ref().is_some_and(|turn| turn.index == 1)
    });
    drop(laptop);

    let _laptop = site(&dirs.1, "Laptop");
    let own = json!({ "machine": laptop_id, "thread_id": "laptop-own" });
    while tools.call("get_thread", own.clone()).is_err() {}
    let cancelled = tools
        .call(
            "control_thread",
            json!({ "machine": laptop_id, "changes": [{ "thread_id": child, "op": "cancel" }] }),
        )
        .unwrap();
    assert_eq!(item(cancelled), ("applied".to_owned(), String::new()));
}

#[test]
fn a_retried_batch_names_nothing_the_machine_no_longer_reaches() {
    let pair = pair("retry-reach");
    let send = || {
        on_machine(
            &pair,
            "send_message",
            json!({
                "thread_ids": ["laptop-own"], "text": "Status?", "mode": "queue",
                "request_id": "ask-1",
            }),
        )
        .unwrap()
    };
    assert_eq!(send()["results"][0]["title"], "Lead");

    pair.laptop
        .machine
        .group(GroupAction::SetInbound(Inbound::Dispatch));
    let retried = &send()["results"][0];
    assert_eq!(retried["title"], Value::Null);
    assert!(
        retried["reason"]
            .as_str()
            .unwrap()
            .starts_with(MACHINE_REFUSES)
    );
}

#[test]
fn a_message_scheduled_beyond_what_a_machine_can_hold_is_refused_there() {
    let pair = pair("far-future");
    let sent = on_machine(
        &pair,
        "send_message",
        json!({
            "thread_ids": ["laptop-own"], "text": "Later.",
            "mode": { "schedule": { "at": u64::MAX } },
        }),
    )
    .unwrap();
    let (outcome, reason) = item(sent);
    assert_eq!(outcome, "skipped");
    assert!(
        reason.contains("later than this machine can hold"),
        "{reason}"
    );
    on_machine(&pair, "get_thread", json!({ "thread_id": "laptop-own" })).unwrap();
}

#[test]
fn attachments_from_another_machine_are_kept_all_or_none() {
    use base64::Engine as _;
    let pair = pair("attachments-whole");
    let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let request = MachineRequest::Control {
        caller: MachineCaller {
            thread_id: "lead".into(),
            title: "Lead".into(),
            request_id: None,
        },
        tool: "send_message".into(),
        args: json!({
            "thread_ids": ["laptop-own"], "text": "See these.", "mode": "queue",
            (super::threads::SENT_ATTACHMENTS): [
                { "media_type": "image/png", "data_base64": encode(b"\x89PNG\r\n\x1a\n"), "source_path": "one.png" },
                { "media_type": "image/png", "data_base64": "not base64!", "source_path": "two.png" },
            ],
        }),
    };
    let answer = smol::block_on(pair.desk.machine.link.call(&pair.laptop_id, request, None));
    assert!(answer.is_err(), "{answer:?}");
    let dir =
        tcode_services::user_files::attachment_dir(&pair.dirs.1.0.join("store"), "laptop-own");
    let kept = std::fs::read_dir(&dir).map_or(0, |files| files.count());
    assert_eq!(kept, 0, "{}", dir.display());
}

#[test]
fn a_space_member_s_batch_settle_leaves_the_lead_s_private_children_alone() {
    let dir = super::real_group::TestDir::new("space-private");
    seed_real(&dir, "desk-project", Some("lead"));
    seed_real(&dir, "private-project", None);
    let store = tcode_services::store::SessionStore::open_at(dir.0.join("store")).unwrap();
    let mut child = SessionMeta::new(ProviderKind::Codex, dir.0.join("private-project"), None);
    child.id = "private-child".into();
    child.parent_session_id = Some("lead".into());
    child.project_id = Some("private-project".into());
    store.upsert_meta(&child).unwrap();
    drop(store);
    let desk = site(&dir, "Desk");

    let member = desk.machine.mux.attach(
        tcode_protocol::Principal::Space {
            policy_revision: 1,
            space_id: "space-a".into(),
            space_name: "Team A".into(),
            project_ids: vec!["desk-project".into()],
            device_id: "member".into(),
            device_name: "Member".into(),
            policy: tcode_protocol::SpacePolicy::unrestricted(),
        },
        tcode_client::attachment::AttachmentPolicy::LOCAL,
    );
    let member = tcode_client::HostLink::new(member.to_host, member.from_host);
    let pump = member.clone();
    smol::spawn(async move { pump.pump().await }).detach();
    let settled = member
        .command_blocking(Command::SettleChildren {
            session_id: "lead".into(),
        })
        .unwrap();
    let tcode_protocol::CommandResponse::ChildrenSettled(settled) = settled else {
        panic!("{settled:?}");
    };
    assert!(
        settled
            .settled
            .iter()
            .chain(&settled.skipped)
            .all(|child| child.thread_id != "private-child"),
        "{settled:?}"
    );
}

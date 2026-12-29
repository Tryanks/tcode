use super::*;
use serde_json::json;
use tcode_client::machines::{GroupStanding, MachineCall, MachineLink, MachineStanding};
use tcode_protocol::test_support::cmd;
use tcode_protocol::{
    Inbound, MachineCaller, MachineRequest, MachineResponse, MachineRoles, Principal, Query,
    QueryResponse, UpdateRequest,
};

const HOME: &str = "home";
const WORK: &str = "work";
const DESK: &str = "desk";

struct Grouped {
    state: TestEntity,
    providers: Providers,
    calls: smol::channel::Receiver<MachineCall>,
}

fn block(group: &str, inbound: Inbound, accept_updates: bool) -> GroupStanding {
    GroupStanding {
        id: group.into(),
        roles: MachineRoles {
            inbound,
            accept_updates,
            ..MachineRoles::default()
        },
        machines: vec![DESK.into()],
    }
}

fn grouped(cx: &mut TestAppContext, store: &TestStore) -> Grouped {
    let link = MachineLink::new();
    link.set_standing(MachineStanding {
        roles: MachineRoles::default(),
        groups: vec![
            block(HOME, Inbound::All, true),
            block(WORK, Inbound::Off, false),
        ],
    });
    let calls = link.serve();
    let (state, providers) = controlled_host(cx, store);
    state.update(cx, |state, _| state.attach_machine_link(Some(link)));
    state.subscribe(cx, Topic::Index);
    Grouped {
        state,
        providers,
        calls,
    }
}

fn thread(store: &TestStore, id: &str) {
    let cwd = store.root().join(id);
    std::fs::create_dir_all(&cwd).unwrap();
    let project = Project::from_root(cwd.clone());
    store.upsert_project(&project).unwrap();
    store.thread_in(id, ProviderKind::ClaudeCode, &project.id, &cwd, |_| {});
}

impl Grouped {
    fn running(&self, cx: &mut TestAppContext, played: &Played, id: &str) {
        played.start_turn(cx, "turn");
        cx.run_until_seen(|view| view.status(id).running_turn.is_some());
    }

    fn end(&self, cx: &mut TestAppContext, played: &Played, id: &str) {
        played.play([completed_turn("turn")]);
        cx.run_until_seen(|view| view.status(id).running_turn.is_none());
    }

    fn asks_within(&self, cx: &mut TestAppContext, played: &Played) -> Option<Vec<String>> {
        let answered =
            McpClient::connect_server(&played.options, agent::McpRegistration::SERVER_NAME_CONTROL)
                .call_async("list_machines", json!({}));
        loop {
            if let MachineCall::Machines { reach, reply, .. } = cx.run_until_recv(&self.calls) {
                reply.send_blocking(Ok(Vec::new())).unwrap();
                cx.run_until_recv(&answered);
                return reach;
            }
        }
    }

    fn start_child(&self, cx: &mut TestAppContext, lead: &Played) -> (String, Played) {
        let started = self.providers.count();
        let answer = lead
            .control(
                cx,
                "start_thread",
                json!({
                    "subagent": true, "provider": "codex", "message": "look around",
                    "request_id": "child",
                }),
            )
            .unwrap();
        let id = answer["thread_id"].as_str().unwrap().to_owned();
        self.state.open(cx, &id);
        let child = self.providers.started(cx, started);
        self.running(cx, &child, &id);
        (id, child)
    }

    fn requests(
        &self,
        cx: &mut TestAppContext,
        group: &str,
        tool: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let desk = Principal::Machine {
            machine_id: DESK.into(),
            machine_name: "Desk".into(),
        };
        let request = Query::Machine(MachineRequest::Control {
            caller: MachineCaller {
                thread_id: "there".into(),
                title: "There".into(),
                request_id: Some("request".into()),
            },
            tool: tool.into(),
            args,
        });
        self.state
            .query_within(cx, desk, &[group], request)
            .map(|answer| {
                extract!(answer, QueryResponse::Machine(MachineResponse::Control(value)) => value)
            })
            .map_err(|error| error.code)
    }
}

fn only(group: &str) -> Option<Vec<String>> {
    Some(vec![group.to_owned()])
}

#[test]
fn a_turn_and_the_subagent_it_starts_reach_only_the_groups_of_whoever_sent_it() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-reach-turn");
    thread(&store, "lead");
    let host = grouped(cx, &store);
    host.state.open(cx, "lead");
    host.state
        .command_within(cx, &[HOME], cmd::send("lead", "Go"))
        .unwrap();
    let lead = host.providers.started(cx, 0);
    host.running(cx, &lead, "lead");
    assert_eq!(host.asks_within(cx, &lead), only(HOME));

    let (child_id, child) = host.start_child(cx, &lead);
    assert_eq!(host.asks_within(cx, &child), only(HOME));
    let shown = serde_json::to_string(&[
        cx.seen().session("lead").unwrap(),
        cx.seen().session(&child_id).unwrap(),
    ])
    .unwrap();
    assert!(!shown.contains(&format!("\"{HOME}\"")), "{shown}");

    host.state
        .cmd_ok(cx, cmd::steer("lead", "And everywhere else"));
    lead.next_steer(cx);
    assert_eq!(host.asks_within(cx, &lead), None);

    host.end(cx, &lead, "lead");
    host.state
        .command_within(cx, &[], cmd::send("lead", "From a device in no group"))
        .unwrap();
    host.running(cx, &lead, "lead");
    let refused = lead.control(cx, "list_machines", json!({})).unwrap_err();
    assert!(refused.contains("reaches none"), "{refused}");
}

#[test]
fn a_subagent_s_report_wakes_its_lead_within_the_reach_it_was_started_with() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-reach-report");
    thread(&store, "lead");
    let host = grouped(cx, &store);
    host.state.open(cx, "lead");
    host.state
        .command_within(cx, &[HOME], cmd::send("lead", "Go"))
        .unwrap();
    let lead = host.providers.started(cx, 0);
    host.running(cx, &lead, "lead");
    let (child_id, child) = host.start_child(cx, &lead);
    host.end(cx, &lead, "lead");
    host.state.send(cx, "lead", "Something of the owner's");
    host.running(cx, &lead, "lead");
    host.end(cx, &lead, "lead");

    child.play([report_result_event("report", "done")]);
    host.end(cx, &child, &child_id);
    host.running(cx, &lead, "lead");
    assert_eq!(host.asks_within(cx, &lead), only(HOME));
}

#[test]
fn a_turn_continued_after_a_restart_keeps_its_reach() {
    let store = TestStore::new("tcode-reach-restart");
    store.save_settings(&Settings {
        continue_on_restart: true,
        ..Settings::default()
    });
    thread(&store, "lead");
    {
        let cx = &mut TestAppContext::default();
        let host = grouped(cx, &store);
        host.state.open(cx, "lead");
        host.state
            .command_within(cx, &[HOME], cmd::send("lead", "Go"))
            .unwrap();
        let lead = host.providers.started(cx, 0);
        host.running(cx, &lead, "lead");
    }
    let cx = &mut TestAppContext::default();
    let host = grouped(cx, &store);
    host.state.open(cx, "lead");
    let lead = host.providers.started(cx, 0);
    host.running(cx, &lead, "lead");
    assert_eq!(host.asks_within(cx, &lead), only(HOME));
}

#[test]
fn a_machine_in_two_groups_is_held_to_the_one_its_request_came_through() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-reach-inbound");
    let cwd = store.root().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    let host = grouped(cx, &store);
    let created = host.state.cmd_ok(cx, cmd::create_project(&cwd));
    let project = extract!(created, CommandResponse::ProjectId(Some(id)) => id);
    let start = json!({
        "project_id": project, "provider": "codex", "message": "Build it",
        "request_id": "request",
    });

    assert_eq!(
        host.requests(cx, WORK, "start_thread", start.clone()),
        Err("machine_refuses".into())
    );
    let started = host.requests(cx, HOME, "start_thread", start).unwrap();
    let id = started["thread_id"].as_str().unwrap();
    host.state.open(cx, id);
    let played = host.providers.started(cx, 0);
    host.running(cx, &played, id);
    assert_eq!(host.asks_within(cx, &played), only(HOME));
}

#[test]
fn a_device_s_update_is_held_to_what_its_groups_may_do_here() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-reach-update");
    let host = grouped(cx, &store);
    let mut ask = |groups: &[&str]| {
        let update = Query::UpdateTo(UpdateRequest {
            version: "9.9.9".into(),
            when: String::new(),
        });
        host.state
            .query_within(cx, Principal::Full, groups, update)
            .map(drop)
            .map_err(|error| error.code)
    };
    assert_eq!(ask(&[WORK]), Err("updates_off".into()));
    assert_eq!(ask(&[HOME]), Ok(()));
}

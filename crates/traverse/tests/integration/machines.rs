use serde_json::Value;
use tcode_client::host::Transport;
use tcode_client::machines::{MACHINE_REFUSES, NOT_MEMBER};
use tcode_client::pairing::{PairInvite, PairedHost, parse_pair_url};
use tcode_client::{ConnectionFailure, ConnectionState};
use tcode_protocol::{
    GroupAction, Inbound, MachineRequest, MachineResponse, PROTOCOL_VERSION, ProtocolError,
};
use tcode_traverse::DeviceIdentity;
use tcode_traverse::wire::{self, ClientLine, DeviceClaim, HelloRejection, HostLine};

use crate::common::{self, TestDir, offline_device as device, up, wait_reconnecting, wait_state};
use crate::real_host::{Machine, machine_key, raw};

fn dir(tag: &str) -> TestDir {
    TestDir::new("tcode-machines", tag)
}

fn join(a: &Machine, b: &Machine) {
    a.group(GroupAction::Create {
        name: "Home".into(),
    });
    b.group(GroupAction::Join {
        link: a.host().new_invitation().url(),
        address: Some("127.0.0.1".into()),
        access: None,
    });
}

fn code(result: Result<MachineResponse, ProtocolError>) -> String {
    match result {
        Ok(resp) => panic!("answered {resp:?}"),
        Err(err) => err.code,
    }
}

async fn first_answer(conn: &iroh::endpoint::Connection, first: &ClientLine) -> HostLine {
    let (mut send, recv) = conn.open_bi().await.unwrap();
    wire::write_line(&mut send, first).await.unwrap();
    let mut reader = wire::reader(recv);
    wire::read_control_within::<HostLine>(&mut reader, wire::MAX_CONTROL_LINE)
        .await
        .unwrap()
}

async fn machine_stream(conn: &iroh::endpoint::Connection, req: &MachineRequest) -> HostLine {
    let (mut send, recv) = conn.open_bi().await.unwrap();
    wire::write_line(
        &mut send,
        &ClientLine::Machine {
            protocol_version: PROTOCOL_VERSION,
            version: None,
            group: None,
        },
    )
    .await
    .unwrap();
    wire::write_line(&mut send, req).await.unwrap();
    send.finish().unwrap();
    let mut reader = wire::reader(recv);
    match wire::read_control_within::<HostLine>(&mut reader, wire::MAX_LINE)
        .await
        .unwrap()
    {
        HostLine::MachineReply { result, .. } => HostLine::MachineReply {
            result,
            version: None,
        },
        other => other,
    }
}

fn pong() -> HostLine {
    HostLine::MachineReply {
        result: Ok(MachineResponse::Pong),
        version: None,
    }
}

#[test]
fn only_the_group_s_machines_open_machine_streams_and_they_open_nothing_else() {
    let (a_dir, b_dir) = (dir("admit-a"), dir("admit-b"));
    let a = Machine::start(&a_dir, "Desk");
    let mut b = Machine::start(&b_dir, "Laptop");
    join(&a, &b);

    assert_eq!(
        b.call(&a.id(), MachineRequest::Ping),
        Ok(MachineResponse::Pong)
    );
    let outsider = iroh::SecretKey::generate().public().to_string();
    assert_eq!(code(b.call(&outsider, MachineRequest::Ping)), NOT_MEMBER);

    let dev = raw(iroh::SecretKey::generate());
    let invite: PairInvite = parse_pair_url(&a.host().new_invitation().url()).unwrap();
    tcode_traverse::block_on(async {
        let pairing = dev.connect(a.addr(), wire::ALPN_PAIR).await.unwrap();
        let line = ClientLine::Pair {
            secret: invite.secret.clone(),
            device: DeviceClaim {
                name: "Phone".into(),
                platform: None,
                app_version: None,
            },
            space: None,
        };
        assert!(matches!(
            first_answer(&pairing, &line).await,
            HostLine::Paired { .. }
        ));
        pairing.close(0_u32.into(), b"done");
        let conn = dev.connect(a.addr(), wire::ALPN_MAIN).await.unwrap();
        assert!(
            matches!(
                machine_stream(&conn, &MachineRequest::Ping).await,
                HostLine::Refused { .. }
            ),
            "device opens no machine stream"
        );
    });
    tcode_traverse::block_on(dev.close());

    let stranger = raw(iroh::SecretKey::generate());
    tcode_traverse::block_on(async {
        let conn = stranger.connect(a.addr(), wire::ALPN_MAIN).await.unwrap();
        assert_eq!(
            machine_stream(&conn, &MachineRequest::Ping).await,
            HostLine::HelloRejected {
                reason: HelloRejection::Unpaired,
                version: None
            }
        );
    });
    tcode_traverse::block_on(stranger.close());

    let b_id = b.id();
    b.stop_hosting();
    let as_b = raw(machine_key(&b_dir));
    let conn =
        tcode_traverse::block_on(async { as_b.connect(a.addr(), wire::ALPN_MAIN).await.unwrap() });
    tcode_traverse::block_on(async {
        for first in [
            ClientLine::Hello {
                protocol_version: PROTOCOL_VERSION,
                device: DeviceClaim {
                    name: "Laptop".into(),
                    platform: None,
                    app_version: None,
                },
                version: None,
            },
            ClientLine::Connect {
                host: "127.0.0.1".into(),
                port: 1,
            },
            ClientLine::Ssh,
            ClientLine::Original {
                target: tcode_protocol::OriginalTarget::File {
                    path: a_dir.0.join("traverse.json"),
                },
            },
        ] {
            let answer = first_answer(&conn, &first).await;
            assert!(
                matches!(answer, HostLine::Refused { .. }),
                "{first:?} was answered {answer:?}"
            );
        }
        assert_eq!(machine_stream(&conn, &MachineRequest::Ping).await, pong());
    });

    a.group(GroupAction::RemoveMachine(b_id));
    tcode_traverse::block_on(async {
        let HostLine::MachineReply { result, .. } =
            machine_stream(&conn, &MachineRequest::Ping).await
        else {
            panic!("no machine reply")
        };
        assert_eq!(code(result), NOT_MEMBER);
        conn.close(0_u32.into(), b"done");
        let again = as_b.connect(a.addr(), wire::ALPN_MAIN).await.unwrap();
        assert_eq!(
            machine_stream(&again, &MachineRequest::Ping).await,
            HostLine::HelloRejected {
                reason: HelloRejection::Unpaired,
                version: None
            }
        );
    });
    tcode_traverse::block_on(as_b.close());
}

fn refused(result: Result<MachineResponse, ProtocolError>) -> bool {
    match result {
        Err(e) if e.code == MACHINE_REFUSES => true,
        Err(e) if e.code == NOT_MEMBER || e.code == "machine_unreachable" => {
            panic!("request never reached host: {}", e.code)
        }
        _ => false,
    }
}

#[test]
fn moves_follow_accept_projects_and_invisibility_replies_always_come_back_and_a_label_reaches_every_member()
 {
    let (a_dir, b_dir) = (dir("gate-a"), dir("gate-b"));
    let (a, b) = (
        Machine::start(&a_dir, "Desk"),
        Machine::start(&b_dir, "Laptop"),
    );
    join(&a, &b);
    let to_a = a.id();
    let project = || MachineRequest::MoveCommit {
        move_id: "move".into(),
    };
    let reply = || MachineRequest::ReportTaken {
        child_thread_id: "child".into(),
        report: None,
    };

    assert!(!refused(b.call(&to_a, project())) && !refused(b.call(&to_a, reply())));
    let info = a
        .group(GroupAction::SetAcceptProjects(false))
        .group
        .unwrap();
    assert!(!info.accept_projects);
    assert!(refused(b.call(&to_a, project())) && !refused(b.call(&to_a, reply())));
    b.eventually("the desk report what it takes", |state| {
        state.group.as_ref().is_some_and(|g| {
            g.machines
                .iter()
                .any(|m| m.id == to_a && m.accepts_projects == Some(false))
        })
    });

    a.group(GroupAction::SetAcceptProjects(true));
    a.group(GroupAction::SetInvisible(true));
    assert!(refused(b.call(&to_a, project())) && !refused(b.call(&to_a, reply())));
    assert_eq!(a.link.standing().roles.effective_inbound(), Inbound::Off);
    assert!(
        a.host()
            .hosting(tcode_protocol::HostingAction::Group(
                GroupAction::SetInbound(Inbound::ReadOnly)
            ))
            .is_err(),
        "what invisibility covers stays locked"
    );
    a.group(GroupAction::SetInvisible(false));
    assert_eq!(a.link.standing().roles.effective_inbound(), Inbound::All);
    assert!(!refused(b.call(&to_a, project())));

    let to_b = b.id();
    a.group(GroupAction::SetLabel {
        machine: to_b.clone(),
        label: Some("  Travel laptop ".into()),
    });
    b.eventually("the desk's label for the laptop", |state| {
        state.group.as_ref().is_some_and(|g| {
            g.machines
                .iter()
                .any(|m| m.id == to_b && m.label.as_deref() == Some("Travel laptop"))
        })
    });
}

#[test]
fn invisibility_outlives_being_removed_from_the_group() {
    let (a_dir, b_dir) = (dir("invisible-a"), dir("invisible-b"));
    let (a, b) = (
        Machine::start(&a_dir, "Desk"),
        Machine::start(&b_dir, "Laptop"),
    );
    join(&a, &b);
    b.group(GroupAction::SetInvisible(true));
    a.group(GroupAction::RemoveMachine(b.id()));
    b.eventually("the laptop learn it was removed", |state| {
        state.group.is_none()
    });
    let roles = b.state().roles.unwrap();
    assert!(roles.invisible && roles.effective_inbound() == Inbound::Off);
}

fn pair(machine: &Machine, dev: &DeviceIdentity) -> PairedHost {
    let invite = parse_pair_url(&machine.host().new_invitation().url()).unwrap();
    common::pair_local(&invite, dev).unwrap()
}

fn ask(transport: &Transport, id: u64, payload: Value) -> Value {
    transport
        .to_host
        .send_blocking(format!(
            "{}\n",
            serde_json::json!({"id": id, "payload": payload})
        ))
        .unwrap();
    while let Ok(line) = transport.from_host.recv_blocking() {
        let val: Value = serde_json::from_str(line.trim_end()).unwrap();
        if val["content"]["id"].as_u64() == Some(id)
            || val["content"]["request_id"].as_u64() == Some(id)
        {
            return val;
        }
    }
    panic!("no answer to {id}");
}

fn command_accepted(transport: &Transport, id: u64) -> bool {
    let ack = ask(
        transport,
        id,
        serde_json::json!({"type": "command", "content": {"type": "cycle_project_sort"}}),
    );
    assert_eq!(ack["type"], "ack");
    ack["content"]["result"].get("Ok").is_some()
}

#[test]
fn view_only_and_invisibility_hold_without_a_group_and_a_device_cannot_close_a_machine_with_no_way_back()
 {
    let (desk_dir, phone_dir) = (dir("view"), dir("view-phone"));
    let desk = Machine::start(&desk_dir, "Desk");
    let phone = device(&phone_dir, "Phone");
    let saved = pair(&desk, &phone);
    let transport = tcode_traverse::connect(&saved, &phone);
    wait_state(&transport, up);
    assert!(command_accepted(&transport, 1));

    let set = |id: u64, action: Value| {
        ask(
            &transport,
            id,
            serde_json::json!({"type": "query", "content": {"type": "hosting", "content": {"action": {"type": "group", "content": action}}}}),
        )
    };
    let answer = set(
        2,
        serde_json::json!({"type": "set_invisible", "content": true}),
    );
    assert!(answer["content"]["result"].get("Err").is_some(), "{answer}");
    let answer = set(
        3,
        serde_json::json!({"type": "set_view_only", "content": true}),
    );
    assert!(answer["content"]["result"].get("Err").is_some(), "{answer}");
    assert!(!desk.state().roles.unwrap().view_only);

    desk.host()
        .set_own_interfaces(tcode_protocol::OwnInterfaces {
            window: false,
            browser: true,
        });
    let view_only = |id: u64, on: bool| {
        format!(
            "{}\n",
            serde_json::json!({"id": id, "payload": {"type": "query", "content": {"type": "hosting", "content": {"action": {"type": "group", "content": {"type": "set_view_only", "content": on}}}}}})
        )
    };
    transport
        .to_host
        .send_blocking(view_only(4, true) + &view_only(40, false))
        .unwrap();
    wait_reconnecting(&transport);
    let answer = std::iter::from_fn(|| transport.from_host.try_recv().ok())
        .map(|line| serde_json::from_str::<Value>(line.trim_end()).unwrap())
        .find(|val| val["content"]["id"].as_u64() == Some(4))
        .expect("the change was answered before the connection closed");
    assert!(answer["content"]["result"].get("Ok").is_some(), "{answer}");
    assert!(desk.state().group.is_none() && desk.state().roles.unwrap().view_only);
    wait_state(&transport, up);
    assert!(!command_accepted(&transport, 5));
    let scope = ask(
        &transport,
        6,
        serde_json::json!({"type": "subscribe", "content": {"topic": {"type": "scope"}, "after": null}}),
    );
    assert_eq!(
        (
            &scope["content"]["event"]["type"],
            &scope["content"]["event"]["content"]["view_only"]
        ),
        (
            &serde_json::json!("scope_snapshot"),
            &serde_json::json!(true)
        )
    );
    let ping = ask(
        &transport,
        7,
        serde_json::json!({"type": "query", "content": {"type": "ping"}}),
    );
    assert_eq!(ping["content"]["result"]["Ok"]["type"], "pong");

    desk.group(GroupAction::SetInvisible(true));
    wait_state(&transport, |state| {
        matches!(
            state,
            ConnectionState::Reconnecting {
                reason: Some(ConnectionFailure::AccessClosed),
                ..
            }
        )
    });
    desk.group(GroupAction::SetInvisible(false));
    wait_state(&transport, up);
}

mod common;
#[path = "common/host.rs"]
mod real_host;

use common::{
    TestDir, offline_device as device, start_host, up, wait_reconnecting, wait_rejected, wait_state,
};
use serde_json::Value;
use tcode_client::ConnectionFailure;
use tcode_client::host::Transport;
use tcode_client::machines::{MACHINE_REFUSES, MachineLink, NOT_MEMBER};
use tcode_client::pairing::{PairInvite, PairedHost, parse_pair_url};
use tcode_protocol::{
    GroupAction, GroupDeviceAccess, HostingAction, HostingState, MachineCaller, MachineRequest,
    MachineResponse, PROTOCOL_VERSION, ProtocolError,
};
use tcode_traverse::wire::{self, ClientLine, DeviceClaim, HelloRejection, HostLine};
use tcode_traverse::{DeviceIdentity, HostMux, TraverseHost};

fn dir(tag: &str) -> TestDir {
    TestDir::new("tcode-machines", tag)
}

struct Machine {
    host: Option<TraverseHost>,
    runtime: Option<tcode_runtime::pipe::SpawnedHost>,
    mux: HostMux,
    link: MachineLink,
}

impl Machine {
    fn start(dir: &TestDir, name: &str) -> Self {
        let link = MachineLink::new();
        let services = tcode_runtime::pipe::HostServices {
            machines: Some(link.clone()),
            ..Default::default()
        };
        let (runtime, mux) = real_host::spawn(&dir.0, services, |_| {});
        let mux = mux.with_machine_link(link.clone());
        let host = start_host(mux.clone(), dir, name, None);
        Self {
            host: Some(host),
            runtime: Some(runtime),
            mux,
            link,
        }
    }

    fn host(&self) -> &TraverseHost {
        self.host.as_ref().unwrap()
    }

    fn id(&self) -> String {
        self.host().endpoint_id()
    }

    fn addr(&self) -> iroh::EndpointAddr {
        let sock =
            std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, self.host().addr().port));
        iroh::EndpointAddr::from_parts(self.id().parse().unwrap(), [iroh::TransportAddr::Ip(sock)])
    }

    fn group(&self, action: GroupAction) -> HostingState {
        self.host()
            .hosting(HostingAction::Group(action))
            .unwrap_or_else(|e| panic!("{e:?}"))
    }

    fn state(&self) -> HostingState {
        self.host().hosting(HostingAction::State).unwrap()
    }

    fn call(
        &self,
        machine: &str,
        request: MachineRequest,
    ) -> Result<MachineResponse, ProtocolError> {
        tcode_traverse::block_on(self.link.call(machine, request))
    }

    fn stop_hosting(&mut self) {
        if let Some(host) = self.host.take() {
            host.shutdown();
        }
    }

    fn eventually(&self, what: &str, check: impl Fn(&HostingState) -> bool) {
        let changes = self.host().hosting_events();
        while !check(&self.state()) {
            changes
                .recv_blocking()
                .unwrap_or_else(|_| panic!("never saw {what}"));
        }
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.stop_hosting();
        if let Some(rt) = self.runtime.take() {
            real_host::stop(rt, &self.mux);
        }
    }
}

fn join(a: &Machine, b: &Machine) {
    a.group(GroupAction::Create {
        name: "Home".into(),
    });
    b.group(GroupAction::Join {
        link: a.host().new_invitation().url(),
        address: Some("127.0.0.1".into()),
    });
}

fn code(result: Result<MachineResponse, ProtocolError>) -> String {
    match result {
        Ok(resp) => panic!("answered {resp:?}"),
        Err(err) => err.code,
    }
}

fn raw(key: iroh::SecretKey) -> iroh::Endpoint {
    tcode_traverse::block_on(
        iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
            .relay_mode(iroh::RelayMode::Disabled)
            .secret_key(key)
            .transport_config(wire::transport_config())
            .bind(),
    )
    .unwrap()
}

fn machine_key(dir: &TestDir) -> iroh::SecretKey {
    let file: Value =
        serde_json::from_slice(&std::fs::read(dir.0.join("traverse.json")).unwrap()).unwrap();
    let hex = file["secret_key"].as_str().unwrap();
    let mut bytes = [0_u8; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
    }
    iroh::SecretKey::from_bytes(&bytes)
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
        },
    )
    .await
    .unwrap();
    wire::write_line(&mut send, req).await.unwrap();
    send.finish().unwrap();
    let mut reader = wire::reader(recv);
    wire::read_control_within::<HostLine>(&mut reader, wire::MAX_LINE)
        .await
        .unwrap()
}

fn pong() -> HostLine {
    HostLine::MachineReply {
        result: Ok(MachineResponse::Pong),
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
                reason: HelloRejection::Unpaired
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
                },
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
        let HostLine::MachineReply { result } = machine_stream(&conn, &MachineRequest::Ping).await
        else {
            panic!("no machine reply")
        };
        assert_eq!(code(result), NOT_MEMBER);
        conn.close(0_u32.into(), b"done");
        let again = as_b.connect(a.addr(), wire::ALPN_MAIN).await.unwrap();
        assert_eq!(
            machine_stream(&again, &MachineRequest::Ping).await,
            HostLine::HelloRejected {
                reason: HelloRejection::Unpaired
            }
        );
    });
    tcode_traverse::block_on(as_b.close());
}

fn passes(result: Result<MachineResponse, ProtocolError>) -> bool {
    match result {
        Ok(_) => true,
        Err(e) if e.code == MACHINE_REFUSES => false,
        Err(e) if e.code == NOT_MEMBER || e.code == "machine_unreachable" => {
            panic!("request never reached host: {}", e.code)
        }
        Err(_) => true,
    }
}

#[test]
fn a_machine_s_switches_gate_threads_and_projects_replies_always_come_back_and_a_label_reaches_every_member()
 {
    let (a_dir, b_dir) = (dir("gate-a"), dir("gate-b"));
    let (a, b) = (
        Machine::start(&a_dir, "Desk"),
        Machine::start(&b_dir, "Laptop"),
    );
    join(&a, &b);
    let to_a = a.id();
    let thread = || MachineRequest::Control {
        caller: MachineCaller {
            thread_id: "lead".into(),
            title: "Lead".into(),
            request_id: None,
        },
        tool: "start_thread".into(),
        args: serde_json::json!({}),
    };
    let project = || MachineRequest::MoveStatus {
        move_id: "move".into(),
    };
    let reply = || MachineRequest::ReportTaken {
        child_thread_id: "child".into(),
    };

    assert!(
        passes(b.call(&to_a, thread()))
            && !passes(b.call(&to_a, project()))
            && passes(b.call(&to_a, reply()))
    );

    a.group(GroupAction::SetAcceptThreads(false));
    let info = a.group(GroupAction::SetAcceptProjects(true)).group.unwrap();
    assert_eq!((info.accept_threads, info.accept_projects), (false, true));
    assert!(
        !passes(b.call(&to_a, thread()))
            && passes(b.call(&to_a, project()))
            && passes(b.call(&to_a, reply()))
    );
    b.eventually("the desk report what it takes", |state| {
        state.group.as_ref().is_some_and(|g| {
            g.machines.iter().any(|m| {
                m.id == to_a && m.accepts_threads == Some(false) && m.accepts_projects == Some(true)
            })
        })
    });

    a.group(GroupAction::SetAcceptThreads(true));
    for access in [GroupDeviceAccess::View, GroupDeviceAccess::None] {
        let info = a.group(GroupAction::SetDeviceAccess(access)).group.unwrap();
        assert_eq!(
            (info.accept_threads, info.accept_projects),
            (false, false),
            "{access:?}"
        );
        assert!(
            !passes(b.call(&to_a, thread()))
                && !passes(b.call(&to_a, project()))
                && passes(b.call(&to_a, reply()))
        );
    }
    let info = a
        .group(GroupAction::SetDeviceAccess(GroupDeviceAccess::Operate))
        .group
        .unwrap();
    assert_eq!((info.accept_threads, info.accept_projects), (true, true));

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
fn a_device_connected_before_view_only_comes_back_unable_to_change_anything() {
    let (desk_dir, phone_dir) = (dir("view"), dir("view-phone"));
    let desk = Machine::start(&desk_dir, "Desk");
    let phone = device(&phone_dir, "Phone");
    let saved = pair(&desk, &phone);
    desk.group(GroupAction::Create {
        name: "Home".into(),
    });
    let transport = tcode_traverse::connect(&saved, &phone);
    wait_state(&transport, up);
    assert!(command_accepted(&transport, 1));

    desk.group(GroupAction::SetDeviceAccess(GroupDeviceAccess::View));
    wait_reconnecting(&transport);
    wait_state(&transport, up);
    assert!(!command_accepted(&transport, 2));
    let scope = ask(
        &transport,
        3,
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
    let index = ask(
        &transport,
        4,
        serde_json::json!({"type": "subscribe", "content": {"topic": {"type": "index"}, "after": null}}),
    );
    assert_eq!(index["content"]["event"]["type"], "index_snapshot");
    let ping = ask(
        &transport,
        5,
        serde_json::json!({"type": "query", "content": {"type": "ping"}}),
    );
    assert_eq!(ping["content"]["result"]["Ok"]["type"], "pong");

    desk.group(GroupAction::SetDeviceAccess(GroupDeviceAccess::None));
    wait_rejected(&transport, ConnectionFailure::AccessClosed);
}

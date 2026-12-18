mod common;
#[path = "common/host.rs"]
mod real_host;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{TestDir, offline_device, wait_rejected};
use real_host::{Machine, machine_key, raw};
use serde_json::{Value, json};
use tcode_client::ConnectionFailure;
use tcode_client::machines::PROTOCOL_MISMATCH;
use tcode_client::pairing::{PairInvite, parse_pair_url, remember_host};
use tcode_protocol::{
    BuildVersion, GroupAction, MachineRequest, UpdateReply, UpdateRequest, UpdateWay,
};
use tcode_traverse::wire;

struct Released {
    child: std::process::Child,
    dir: TestDir,
    port: u16,
}

impl Released {
    #[allow(clippy::disallowed_methods)] // The released binary is the peer under test.
    fn start(binary: &Path, tag: &str) -> Self {
        let dir = TestDir::new("tcode-released", tag);
        let port = std::net::UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let browser = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let child = std::process::Command::new(binary)
            .args(["serve", "--name", "Released", "--traverse", "off"])
            .arg("--data-dir")
            .arg(&dir.0)
            .args(["--port", &port.to_string()])
            .args(["--browser-listen", &browser.to_string()])
            .env("TCODE_DATA_DIR", &dir.0)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::inherit())
            .spawn()
            .unwrap();
        Self { child, dir, port }
    }

    fn invitation(&self) -> String {
        let path = self.dir.0.join("invitation.json");
        for _ in 0..600 {
            if let Ok(bytes) = std::fs::read(&path)
                && let Ok(file) = serde_json::from_slice::<Value>(&bytes)
                && let Some(invite) = file["invite"].as_str()
            {
                return invite.to_owned();
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("the released host wrote no invitation");
    }

    fn addr(&self, id: &str) -> iroh::EndpointAddr {
        let sock = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, self.port));
        iroh::EndpointAddr::from_parts(id.parse().unwrap(), [iroh::TransportAddr::Ip(sock)])
    }
}

impl Drop for Released {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn answer(conn: &iroh::endpoint::Connection, lines: &[Value]) -> Option<Value> {
    let (mut send, recv) = conn.open_bi().await.unwrap();
    for line in lines {
        wire::write_line(&mut send, line).await.unwrap();
    }
    send.finish().unwrap();
    let mut reader = wire::reader(recv);
    wire::read_line(&mut reader, wire::MAX_LINE)
        .await
        .ok()
        .flatten()
        .map(|line| serde_json::from_str(&line).unwrap())
}

async fn pair(dev: &iroh::Endpoint, addr: iroh::EndpointAddr, invite: &PairInvite) -> Value {
    let pairing = dev.connect(addr, wire::ALPN_PAIR).await.unwrap();
    let paired = answer(
        &pairing,
        &[json!({"type":"pair","secret":invite.secret,
            "device":{"name":"Phone","platform":"test","app_version":"0.6.0"}})],
    )
    .await
    .unwrap();
    pairing.close(0_u32.into(), b"done");
    paired
}

struct Session {
    send: wire::LineWriter,
    lines: wire::LineStream,
    next: u64,
    _conn: iroh::endpoint::Connection,
}

impl Session {
    async fn open(dev: &iroh::Endpoint, addr: iroh::EndpointAddr, hello: Value) -> (Value, Self) {
        let conn = dev.connect(addr, wire::ALPN_MAIN).await.unwrap();
        let (mut send, recv) = conn.open_bi().await.unwrap();
        wire::write_line(&mut send, &hello).await.unwrap();
        let mut reader = wire::reader(recv);
        let ok = wire::read_line(&mut reader, wire::MAX_LINE)
            .await
            .unwrap()
            .unwrap();
        (
            serde_json::from_str(&ok).unwrap(),
            Self {
                send: wire::LineWriter::new(send),
                lines: wire::LineStream::new(reader),
                next: 1,
                _conn: conn,
            },
        )
    }

    async fn hosting(&mut self, action: Value) -> Value {
        let id = self.next;
        self.next += 1;
        let line = json!({"id":id,"payload":{"type":"query","content":
            {"type":"hosting","content":{"action":action}}}});
        self.send.write_line(&line.to_string()).await.unwrap();
        loop {
            let line = self.lines.read_line(wire::MAX_LINE).await.unwrap().unwrap();
            let message: Value = serde_json::from_str(&line).unwrap();
            if message["type"] == "query_result" && message["content"]["id"] == id {
                return message["content"]["result"]["Ok"]["content"].clone();
            }
        }
    }
}

fn released_binary() -> PathBuf {
    PathBuf::from(std::env::var_os("TCODE_RELEASED_0_5_9").unwrap())
}

fn dir(tag: &str) -> TestDir {
    TestDir::new("tcode-released", tag)
}

#[test]
#[ignore = "needs TCODE_RELEASED_0_5_9, the path of the released v0.5.9 tcode-headless"]
fn a_0_5_9_machine_and_this_build_tell_each_other_apart_and_refuse() {
    let old = Released::start(&released_binary(), "old");
    let invite = parse_pair_url(&old.invitation()).unwrap();
    let old_addr = old.addr(&invite.host_id);

    let dev = raw(iroh::SecretKey::generate());
    let mut old_session = tcode_traverse::block_on(async {
        assert_eq!(
            pair(&dev, old_addr.clone(), &invite).await,
            json!({"type":"paired","host_name":"Released"}),
            "0.5.9 pairs a device whose claim carries a field it does not know"
        );
        let conn = dev
            .connect(old_addr.clone(), wire::ALPN_MAIN)
            .await
            .unwrap();
        let version = serde_json::to_value(BuildVersion::this_build(UpdateWay::default())).unwrap();
        assert_eq!(
            answer(
                &conn,
                &[
                    json!({"type":"hello","protocol_version":tcode_protocol::PROTOCOL_VERSION,
                    "device":{"name":"Phone","app_version":"0.6.0"},"version":version})
                ]
            )
            .await,
            Some(json!({"type":"hello_rejected","reason":"protocol"}))
        );
        let conn = dev
            .connect(old_addr.clone(), wire::ALPN_MAIN)
            .await
            .unwrap();
        assert_eq!(
            answer(&conn, &[json!({"type":"update","version":"0.6.0"})]).await,
            None,
            "0.5.9 ends a stream whose first line it does not know"
        );
        let (ok, session) = Session::open(
            &dev,
            old_addr.clone(),
            json!({"type":"hello","protocol_version":39,"device":{"name":"Phone"}}),
        )
        .await;
        assert_eq!(
            ok,
            json!({"type":"hello_ok","host_name":"Released","protocol_version":39})
        );
        session
    });

    let phone_dir = dir("phone");
    let phone = offline_device(&phone_dir, "Phone");
    let phone_invite =
        tcode_traverse::block_on(old_session.hosting(json!({"type":"new_invitation"})));
    let phone_invite = parse_pair_url(phone_invite["invite"].as_str().unwrap()).unwrap();
    let saved = common::pair_local(&phone_invite, &phone).unwrap();
    let mut dialled = saved.clone();
    dialled.addrs = vec![format!("127.0.0.1:{}", old.port)];
    tcode_traverse::hosts::update_hosts(&phone_dir.0, |hosts| {
        remember_host(hosts, dialled.clone())
    })
    .unwrap();
    let transport = tcode_traverse::connect(&dialled, &phone);
    wait_rejected(&transport, ConnectionFailure::ProtocolMismatch(None));
    assert_eq!(
        tcode_traverse::block_on(tcode_traverse::client::request_update(
            &dialled,
            &phone,
            UpdateRequest {
                version: "0.6.0".into(),
                when: String::new()
            }
        )),
        Ok(UpdateReply::refused(wire::TOO_OLD))
    );

    tcode_traverse::block_on(async {
        let create = json!({"id":99,"payload":{"type":"query","content":{"type":"hosting","content":
            {"action":{"type":"group","content":{"type":"create","content":{"name":"Home"}}}}}}});
        old_session
            .send
            .write_line(&create.to_string())
            .await
            .unwrap();
        old_session._conn.closed().await;
        old_session = Session::open(
            &dev,
            old_addr.clone(),
            json!({"type":"hello","protocol_version":39,"device":{"name":"Phone"}}),
        )
        .await
        .1;
    });
    let join = |machine: &Machine, session: &mut Session| {
        let state = tcode_traverse::block_on(session.hosting(json!({"type":"new_invitation"})));
        machine.group(GroupAction::Join {
            link: state["invite"].as_str().unwrap().to_owned(),
            address: Some("127.0.0.1".into()),
        });
        tcode_traverse::block_on(async {
            session._conn.closed().await;
            *session = Session::open(
                &dev,
                old_addr.clone(),
                json!({"type":"hello","protocol_version":39,"device":{"name":"Phone"}}),
            )
            .await
            .1;
        });
    };
    let (n_dir, c_dir) = (dir("new"), dir("third"));
    let new = Machine::start(&n_dir, "New");
    join(&new, &mut old_session);
    let third = Machine::start(&c_dir, "Third");
    join(&third, &mut old_session);

    let refused = new.call(&invite.host_id, MachineRequest::Ping).unwrap_err();
    assert_eq!(refused.code, PROTOCOL_MISMATCH);
    assert!(refused.message.contains("39"), "{}", refused.message);
    assert_eq!(
        tcode_traverse::block_on(new.link.update(
            &invite.host_id,
            UpdateRequest {
                version: "0.6.0".into(),
                when: String::new()
            }
        )),
        Ok(UpdateReply::refused(wire::TOO_OLD))
    );

    let new_id = new.id();
    third.eventually(
        "the new machine's version, past the 0.5.9 machine",
        |state| {
            let machines = &state.group.as_ref().unwrap().machines;
            let build = |id: &str| machines.iter().find(|machine| machine.id == id).cloned();
            build(&new_id).is_some_and(|machine| {
                machine.version == Some(new.host().version())
                    && machine.accepts_updates == Some(true)
            }) && build(&invite.host_id).is_some_and(|machine| {
                machine.version.is_none() && machine.accepts_updates.is_none()
            })
        },
    );

    drop(old_session);
    let old_key = machine_key(&old.dir);
    drop(old);
    let as_old = raw(old_key);
    tcode_traverse::block_on(async {
        let conn = as_old.connect(new.addr(), wire::ALPN_MAIN).await.unwrap();
        let reply = answer(
            &conn,
            &[
                json!({"type":"machine","protocol_version":39}),
                json!({"type":"ping"}),
            ],
        )
        .await
        .unwrap();
        assert_eq!(reply["type"], "machine_reply");
        assert_eq!(reply["result"]["Err"]["code"], PROTOCOL_MISMATCH);
        assert_eq!(
            reply["version"],
            serde_json::to_value(new.host().version()).unwrap()
        );
    });
}

#[test]
fn a_0_5_9_device_s_hello_is_refused_with_this_machine_s_version_and_listed_as_protocol_39() {
    let m_dir = dir("host");
    let machine = Machine::start(&m_dir, "Desk");
    let invite: PairInvite = parse_pair_url(&machine.host().new_invitation().url()).unwrap();
    let dev = raw(iroh::SecretKey::generate());
    tcode_traverse::block_on(async {
        let paired = dev.connect(machine.addr(), wire::ALPN_PAIR).await.unwrap();
        answer(
            &paired,
            &[json!({"type":"pair","secret":invite.secret,"device":{"name":"Old phone"}})],
        )
        .await
        .unwrap();
        paired.close(0_u32.into(), b"done");
        let conn = dev.connect(machine.addr(), wire::ALPN_MAIN).await.unwrap();
        assert_eq!(
            answer(
                &conn,
                &[json!({"type":"hello","protocol_version":39,"device":{"name":"Old phone"}})]
            )
            .await,
            Some(json!({"type":"hello_rejected","reason":"protocol",
                "version": machine.host().version()}))
        );
        let conn = dev.connect(machine.addr(), wire::ALPN_MAIN).await.unwrap();
        assert_eq!(
            answer(&conn, &[json!({"type":"hologram"})]).await.unwrap()["type"],
            "refused"
        );
        let conn = dev.connect(machine.addr(), wire::ALPN_MAIN).await.unwrap();
        assert_eq!(
            answer(&conn, &[json!({"type":"update","version":"99.0.0"})]).await,
            Some(
                json!({"type":"update_reply","result":"refused","reason":"notify_only",
                "version": machine.host().version()})
            )
        );
    });
    let device = machine.state().devices.into_iter().next().unwrap();
    assert_eq!(
        (device.app_version, device.protocol_version),
        (None, Some(39))
    );

    let stranger = raw(iroh::SecretKey::generate());
    tcode_traverse::block_on(async {
        let conn = stranger
            .connect(machine.addr(), wire::ALPN_MAIN)
            .await
            .unwrap();
        assert_eq!(
            answer(&conn, &[json!({"type":"update","version":"99.0.0"})]).await,
            Some(json!({"type":"hello_rejected","reason":"unpaired"})),
            "a device this machine never admitted learns nothing of its version"
        );
    });
}

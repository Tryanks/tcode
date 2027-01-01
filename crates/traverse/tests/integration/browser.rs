use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;

use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use tcode_client::ConnectionState;
use tcode_client::page::{OwnMachines, PageEvent, PageLine};
use tcode_protocol::{GroupAction, HostingAction, OwnInterfaces};
use tcode_traverse::browser::{BrowserConfig, serve};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use crate::common::{TestDir, invite_to_group, silent_host, start_host};
use crate::real_host;

fn dir(tag: &str) -> TestDir {
    TestDir::new("tcode-browser", tag)
}

fn configure_password(data_dir: &std::path::Path, password: &str) {
    let (salt, mut hash) = ([7_u8; 16], [0_u8; 32]);
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), &salt, 1, &mut hash);
    std::fs::write(
        data_dir.join("remote.json"),
        json!({
            "host_id": "00000000-0000-4000-8000-000000000001",
            "host_name": "Test Host",
            "devices": [],
            "password": {"salt": salt, "hash": hash, "iterations": 1},
        })
        .to_string(),
    )
    .unwrap();
}

fn config(data_dir: PathBuf) -> BrowserConfig {
    BrowserConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        host_name: "Test Host".into(),
        data_dir,
        app: None,
        hosting: None,
        hosting_events: None,
    }
}

fn http(addr: SocketAddr, method: &str, path: &str, body: &str) -> (String, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    let split = bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(bytes[..split].to_vec()).unwrap();
    (
        head.lines().next().unwrap().to_owned(),
        bytes[split + 4..].to_vec(),
    )
}

fn login(addr: SocketAddr, password: &str, name: &str) -> (String, Value) {
    let body =
        json!({"password": password, "device_name": name, "device_id": format!("{name}-id")});
    let (status, bytes) = http(addr, "POST", "/auth/login", &body.to_string());
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

struct Browser(WebSocketStream<tokio::net::TcpStream>);

impl Browser {
    async fn open(addr: SocketAddr) -> Self {
        let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let (socket, _) = tokio_tungstenite::client_async(format!("ws://{addr}/ws"), stream)
            .await
            .unwrap();
        Self(socket)
    }

    async fn hello(addr: SocketAddr, hello: Value) -> (Self, Value) {
        let mut browser = Self::open(addr).await;
        browser.send(hello).await;
        let reply = browser.recv().await;
        (browser, reply)
    }

    async fn send(&mut self, value: Value) {
        self.0
            .send(Message::Text(value.to_string().into()))
            .await
            .unwrap();
    }

    async fn recv(&mut self) -> Value {
        loop {
            match self.0.next().await {
                Some(Ok(Message::Text(text))) => return serde_json::from_str(&text).unwrap(),
                Some(Ok(_)) => continue,
                other => panic!("socket ended: {other:?}"),
            }
        }
    }
}

fn hello(token: &str, name: &str) -> Value {
    json!({"type":"hello","protocol_version":tcode_protocol::PROTOCOL_VERSION,"token":token,"device":{"name":name,"platform":"macOS"}})
}

#[test]
fn static_bundle_get_and_head_share_headers() {
    let dir = dir("static");
    let mut cfg = config(dir.0.clone());
    cfg.app = Some(tcode_traverse::browser::BrowserApp {
        assets: &[
            ("/index.html", b"<html>tcode</html>"),
            ("/fuju_remote.js", b"void 0"),
        ],
        max_input: 0,
        run: |_| Ok(()),
    });
    let silent = silent_host();
    let server = serve(silent.mux.clone(), cfg).unwrap();
    for (path, status, content_type, length) in [
        ("/", "200 OK", "text/html; charset=utf-8", 18),
        (
            "/fuju_remote.js",
            "200 OK",
            "text/javascript; charset=utf-8",
            6,
        ),
        ("/missing", "404 Not Found", "text/plain; charset=utf-8", 9),
    ] {
        let req = |method| {
            let mut stream = TcpStream::connect(server.local_addr()).unwrap();
            write!(
                stream,
                "{method} {path} HTTP/1.1\r\nHost: localhost\r\n\r\n"
            )
            .unwrap();
            let mut result = Vec::new();
            let read = stream.read_to_end(&mut result);
            assert!(read.is_ok() || read.unwrap_err().kind() == std::io::ErrorKind::UnexpectedEof);
            String::from_utf8(result).unwrap()
        };
        let (get, head) = (req("GET"), req("HEAD"));
        let (headers, body) = get.split_once("\r\n\r\n").unwrap();
        assert_eq!(head, format!("{headers}\r\n\r\n"));
        assert!(headers.starts_with(&format!("HTTP/1.1 {status}")));
        assert!(headers.contains(&format!("Content-Type: {content_type}")));
        assert!(headers.contains(&format!("Content-Length: {length}")));
        assert_eq!(body.len(), length);
    }
    server.shutdown();
}

#[test]
fn setup_takes_the_password_alone_and_login_names_the_device() {
    let dir = dir("setup");
    configure_password(&dir.0, "secret password");
    let silent = silent_host();
    let server = serve(silent.mux.clone(), config(dir.0.clone())).unwrap();
    let addr = server.local_addr();
    let post = |path, body: Value| http(addr, "POST", path, &body.to_string()).0;
    assert_eq!(
        post("/auth/setup", json!({"password": "secret password"})),
        "HTTP/1.1 409 Conflict"
    );
    assert_eq!(
        post(
            "/auth/login",
            json!({"password": "secret password", "device_name": "Browser"})
        ),
        "HTTP/1.1 400 Bad Request"
    );
    assert_eq!(
        login(addr, "secret password", "Browser").0,
        "HTTP/1.1 200 OK"
    );
    server.shutdown();
}

#[test]
fn an_upload_chunk_crosses_the_socket_after_the_hello() {
    let dir = dir("chunk");
    let (runtime, mux) = real_host::spawn(&dir.0, Default::default(), |_| {});
    configure_password(&dir.0, "secret password");
    let server = serve(mux.clone(), config(dir.0.clone())).unwrap();
    let addr = server.local_addr();
    let token = login(addr, "secret password", "Chrome").1["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let chunk = tcode_protocol::encode_line(&tcode_protocol::ClientMessage {
        principal: None,
        key: None,
        id: 3,
        payload: tcode_protocol::ClientPayload::Query(tcode_protocol::Query::WriteUpload {
            session_id: "no-such-session".into(),
            path: "upload".into(),
            offset: 0,
            bytes: vec![7; tcode_core::attachments::UPLOAD_CHUNK_BYTES],
        }),
        group: None,
        reach: None,
    })
    .unwrap();
    tcode_traverse::block_on(async {
        let (mut browser, reply) = Browser::hello(addr, hello(&token, "Chrome")).await;
        assert_eq!(reply["type"], "hello_ok");
        browser.send(serde_json::from_str(&chunk).unwrap()).await;
        loop {
            let reply = browser.recv().await;
            if reply["type"] == "query_result" {
                assert_eq!(reply["content"]["id"], 3);
                break;
            }
        }
    });
    server.shutdown();
    real_host::stop(runtime, &mux);
}

#[test]
fn a_browser_following_hosting_hears_another_connect() {
    let dir = dir("follow");
    configure_password(&dir.0, "secret password");
    let silent = silent_host();
    let server = serve(silent.mux.clone(), config(dir.0.clone())).unwrap();
    let addr = server.local_addr();
    let token = |name| {
        login(addr, "secret password", name).1["token"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (chrome, firefox) = (token("Chrome"), token("Firefox"));
    let online = |state: &Value, name: &str| {
        state["content"]["event"]["content"]["devices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["name"] == name && !d["path"].is_null())
    };
    tcode_traverse::block_on(async {
        let (mut one, _) = Browser::hello(addr, hello(&chrome, "Chrome")).await;
        one.send(
            json!({"id":7,"payload":{"type":"subscribe","content":{"topic":{"type":"hosting"}}}}),
        )
        .await;
        let reply = one.recv().await;
        assert_eq!(
            (
                &reply["content"]["request_id"],
                &reply["content"]["event"]["type"]
            ),
            (&json!(7), &json!("hosting_replaced"))
        );
        assert!(online(&reply, "Chrome") && !online(&reply, "Firefox"));

        let (_two, _) = Browser::hello(addr, hello(&firefox, "Firefox")).await;
        loop {
            let pushed = one.recv().await;
            assert_eq!(pushed["content"]["request_id"], Value::Null);
            if online(&pushed, "Firefox") {
                break;
            }
        }
    });
    server.shutdown();
}

#[test]
fn a_bind_beyond_loopback_needs_a_password_first() {
    let dir = dir("lan");
    let silent = silent_host();
    let lan = || BrowserConfig {
        listen: "0.0.0.0:0".parse().unwrap(),
        ..config(dir.0.clone())
    };
    let Err(error) = serve(silent.mux.clone(), lan()) else {
        panic!("a LAN bind without a password must be refused")
    };
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("--password"), "{error}");
    assert!(
        !dir.0.join("remote.json").exists(),
        "a refused bind leaves nothing behind"
    );
    configure_password(&dir.0, "secret password");
    let server = serve(silent.mux.clone(), lan()).unwrap();
    assert!(server.password_configured());
    server.shutdown();
}

#[test]
fn a_page_shows_its_machine_s_groups_and_reaches_their_members_as_its_window() {
    let (nas_dir, desk_dir) = (dir("own-nas"), dir("own-desk"));
    let nas = real_host::Machine::start(&nas_dir, "NAS");
    nas.group(GroupAction::Create {
        name: "Home".into(),
    });
    let silent = silent_host();
    let desk = Arc::new(start_host(silent.mux.clone(), &desk_dir, "Desk", None));
    desk.hosting(HostingAction::Group(GroupAction::Join {
        link: invite_to_group(nas.host()),
        address: Some("127.0.0.1".into()),
        access: None,
    }))
    .unwrap();
    desk.set_own_interfaces(OwnInterfaces {
        window: false,
        browser: true,
    });
    let desk_id = desk.endpoint_id();
    nas.eventually("the page's device in the group", |state| {
        let devices = state.group.iter().flat_map(|group| &group.devices);
        devices
            .filter(|device| device.window)
            .any(|device| device.brought_by.as_ref() == Some(&desk_id))
    });

    configure_password(&desk_dir.0, "secret password");
    let hosting = desk.clone();
    let server = serve(
        silent.mux.clone(),
        BrowserConfig {
            hosting: Some(Arc::new(move |action| hosting.hosting(action))),
            ..config(desk_dir.0.clone())
        },
    )
    .unwrap();
    let addr = server.local_addr();
    let token = login(addr, "secret password", "Chrome").1["token"]
        .as_str()
        .unwrap()
        .to_owned();
    tcode_traverse::block_on(async {
        let (_own, reply) = Browser::hello(addr, hello(&token, "Chrome")).await;
        let own: OwnMachines = serde_json::from_value(reply["machines"].clone()).unwrap();
        assert_eq!((own.id, own.name.as_deref()), (Some(desk_id), Some("Desk")));
        assert_eq!(own.groups[0].name, "Home");
        let hosts = own.hosts.unwrap();
        assert_eq!(hosts[0].host_id, nas.id(), "the member, and not itself");

        let mut to_nas = hello(&token, "Chrome");
        to_nas["machine"] = serde_json::to_value(&hosts[0]).unwrap();
        let (mut one, _) = Browser::hello(addr, to_nas.clone()).await;
        let (mut two, _) = Browser::hello(addr, to_nas).await;
        for page in [&mut one, &mut two] {
            loop {
                let line = page.recv().await.to_string();
                if let Some(PageEvent::Link { state, host }) = PageLine::read(&line)
                    && matches!(state, ConnectionState::Syncing { .. })
                {
                    assert!(host.unwrap().version.is_some());
                    break;
                }
            }
            page.send(
                json!({"id":7,"payload":{"type":"subscribe","content":{"topic":{"type":"index"}}}}),
            )
            .await;
            loop {
                let line = page.recv().await;
                if line["content"]["request_id"] == 7 {
                    assert_eq!(line["content"]["event"]["type"], "index_snapshot");
                    break;
                }
            }
        }
    });
    server.shutdown();
}

#[test]
fn a_page_needs_a_local_origin_and_loses_its_connection_when_the_device_logs_in_again() {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
    let dir = dir("page");
    configure_password(&dir.0, "test password");
    let mut cfg = config(dir.0.clone());
    cfg.app = Some(tcode_traverse::browser::BrowserApp {
        assets: &[],
        max_input: 1024,
        run: |page| {
            let refused = page.storage.write("tcode.outbox.local", Some("[]".into()));
            if refused.err().as_deref() != Some("storage full") {
                return Err(std::io::Error::other("lost storage failure"));
            }
            let transport = page.host.local();
            while let Ok(data) = page.incoming.recv_blocking() {
                let line = String::from_utf8(data).map_err(std::io::Error::other)?;
                if transport.to_host.try_send(line).is_err() {
                    break;
                }
                let Ok(reply) = transport.from_host.recv_blocking() else {
                    break;
                };
                if page.outgoing.send_blocking(reply.into_bytes()).is_err() {
                    break;
                }
            }
            transport.to_host.close();
            Ok(())
        },
    });
    let silent = silent_host();
    let server = serve(silent.mux.clone(), cfg).unwrap();
    let addr = server.local_addr();
    let (_, login_data) = login(addr, "test password", "Tablet");
    let token = &login_data["token"];
    let greeting = |token: &Value| json!({"type":"page","token":token,"device":{"name":"Tablet"}});
    let connect = |origin: String| async move {
        let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
        request
            .headers_mut()
            .insert("origin", origin.parse().unwrap());
        let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        Browser(
            tokio_tungstenite::client_async(request, stream)
                .await
                .unwrap()
                .0,
        )
    };
    tcode_traverse::block_on(async {
        let local = format!("http://{addr}");
        let mut foreign = connect("http://other.test".into()).await;
        foreign.send(greeting(token)).await;
        assert_eq!(foreign.recv().await["type"], "hello_rejected");
        let mut invalid = connect(local.clone()).await;
        invalid.send(greeting(&json!("expired"))).await;
        assert_eq!(invalid.recv().await["type"], "hello_rejected");
        let mut page = connect(local).await;
        page.send(greeting(token)).await;
        let accepted = page.recv().await;
        assert_eq!(accepted["type"], "hello_ok");
        assert_eq!(accepted["host_id"], login_data["host_id"]);
        page.send(json!({})).await;
        let request = page.recv().await;
        assert_eq!(
            request["storage"],
            json!({"type":"write","key":"tcode.outbox.local","value":"[]"})
        );
        page.send(json!({"id":request["id"],"result":{"Err":"storage full"}}))
            .await;
        let subscribe =
            json!({"id":8,"payload":{"type":"subscribe","content":{"topic":{"type":"hosting"}}}});
        page.0
            .send(Message::Binary(subscribe.to_string().into_bytes().into()))
            .await
            .unwrap();
        let Some(Ok(Message::Binary(bytes))) = page.0.next().await else {
            panic!("expected a page update")
        };
        let reply: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(reply["content"]["request_id"], 8);
        assert_eq!(reply["content"]["event"]["type"], "hosting_replaced");
        let (status, _) = login(addr, "test password", "Tablet");
        assert_eq!(status, "HTTP/1.1 200 OK");
        let rejection = tokio::time::timeout(std::time::Duration::from_secs(3), page.recv())
            .await
            .unwrap();
        assert_eq!(rejection["type"], "hello_rejected");
        assert_eq!(rejection["reason"], "token");
        assert!(matches!(
            page.0.next().await,
            Some(Ok(Message::Close(_))) | None
        ));
    });
    server.shutdown();
}

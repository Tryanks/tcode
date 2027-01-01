use serde_json::{Value, json};
use std::{net::TcpStream, time::Duration};
use tcode_traverse::{
    HostMux,
    browser::{BrowserConfig, serve, set_password},
};
use tungstenite::{Message, WebSocket, client::IntoClientRequest};

fn send_json(page: &mut WebSocket<TcpStream>, value: Value) {
    page.send(Message::text(value.to_string())).unwrap();
}

fn next_packet(page: &mut WebSocket<TcpStream>) -> Vec<u8> {
    loop {
        match page.read().unwrap() {
            Message::Binary(packet) => return packet.to_vec(),
            Message::Text(text) => {
                let request: Value = serde_json::from_str(&text).unwrap();
                let id = request["id"].as_u64().unwrap();
                assert!(
                    request["storage"]["key"]
                        .as_str()
                        .unwrap()
                        .starts_with("tcode.")
                );
                send_json(page, json!({"id":id,"result":{"Ok":null}}));
            }
            other => panic!("unexpected message {other:?}"),
        }
    }
}

fn tick(page: &mut WebSocket<TcpStream>, time: f64) {
    let mut message = vec![2, 0, 2];
    message.extend(1_f64.to_le_bytes());
    message.extend(time.to_le_bytes());
    message.push(0);
    page.send(Message::binary(message)).unwrap();
}

fn shortcut(page: &mut WebSocket<TcpStream>) {
    let mut message = vec![2, 4, 6];
    for field in [1_f64, 0., 4., 1., 8., 0.] {
        message.extend(field.to_le_bytes());
    }
    message.push(2);
    for text in ["KeyK", "k"] {
        message.extend((text.len() as u32).to_le_bytes());
        message.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    }
    page.send(Message::binary(message)).unwrap();
}

#[test]
fn a_signed_in_browser_opens_search_on_its_first_keystroke() {
    let directory = tempfile::tempdir().unwrap();
    let password = "local browser test";
    set_password(directory.path(), password, false).unwrap();
    let (commands, _received) = async_channel::unbounded();
    let (_responses, events) = async_channel::unbounded();
    let server = serve(
        HostMux::new(commands, events),
        BrowserConfig {
            listen: "127.0.0.1:0".parse().unwrap(),
            data_dir: directory.path().to_owned(),
            host_name: "Browser test".into(),
            app: Some(tcode_web::APP),
            hosting: None,
            hosting_events: None,
        },
    )
    .unwrap();
    let addr = server.local_addr();
    let origin = format!("http://{addr}");
    let login = ureq::post(format!("{origin}/auth/login"))
        .header("Content-Type", "application/json")
        .send(
            json!({"password":password,"device_id":"first-visit","device_name":"Browser"})
                .to_string()
                .as_str(),
        )
        .unwrap()
        .into_body()
        .read_to_string()
        .unwrap();
    let saved: Value = serde_json::from_str(&login).unwrap();
    let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Origin", origin.parse().unwrap());
    let stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    let (mut page, _) = tungstenite::client(request, stream).unwrap();
    send_json(
        &mut page,
        json!({"type":"page","token":saved["token"],"device":{"name":"Test browser"}}),
    );
    let reply: Value = serde_json::from_str(page.read().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(reply["type"], "hello_ok");
    assert_eq!(reply["host_id"], saved["host_id"]);
    send_json(
        &mut page,
        json!({
            "language":"zh-CN","secure":true,"coarse":false,"device_id":"first-visit",
            "device_name":"Test browser","platform":"macOS","host_id":saved["host_id"],
        }),
    );
    let mut hello = vec![1, 5, 0, 3, 0, 0, 0];
    for number in [1024_f64, 768., 2048., 1536., 2.] {
        hello.extend(number.to_le_bytes());
    }
    hello.extend("zh-CN".encode_utf16().flat_map(u16::to_le_bytes));
    page.send(Message::binary(hello)).unwrap();
    let mut first = false;
    let mut time = 0.;
    let mut search = false;
    for _ in 0..80 {
        let packet = next_packet(&mut page);

        match packet[0] {
            4 => {
                time += 16.;
                tick(&mut page, time);
            }
            5 if !first => {
                first = true;
                shortcut(&mut page);
            }
            20 if first => {
                search = true;
                break;
            }
            _ => {}
        }
    }
    assert!(
        search,
        "the shortcut must open a browser input without clicking first"
    );
    page.close(None).unwrap();
}

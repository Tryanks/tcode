use super::*;
use crate::{Affine, Color, Draw, Image, NodeId, Paint, PaintTarget, Rect};
use std::io::{Read, Write};
use tungstenite::client::IntoClientRequest;

fn get(server: &Server, resource: &str) -> String {
    let mut stream = TcpStream::connect(server.local_addr()).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "GET {resource} HTTP/1.1\r\nHost: {}\r\n\r\n",
        server.local_addr()
    )
    .unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply
}

fn receive(ws: &mut WebSocket<TcpStream>, tag: u8) -> Vec<u8> {
    let msg = ws.read().unwrap().into_data();
    assert_eq!(msg[0], tag);
    msg.to_vec()
}

#[test]
fn browser_handshake_first_frame_and_reset_after_refusal() {
    let (send, receive_addr) = std::sync::mpsc::channel();
    let server = Server::start("127.0.0.1:0", "<Rust>", move |ui| {
        let label = ui.state(String::from("Hello"));
        ui.text(label);
        let address = ui.inbox(move |cx, value| {
            label.set(cx, value);
        });
        send.send(address).unwrap();
    })
    .unwrap();
    let (origin, query) = server.url().split_once("/?").unwrap();
    assert!(get(&server, "/").starts_with("HTTP/1.1 403"));
    let html = get(&server, &format!("/?{query}"));
    assert!(html.contains("<title>&lt;Rust&gt;</title>"));
    for script in ["fuju_domweb.core.js", "fuju_remote.js"] {
        let name = format!("{script}?{query}");
        assert!(html.contains(&name));
        assert!(get(&server, &format!("/{name}")).starts_with("HTTP/1.1 200"));
    }
    let url = format!("ws://{}/socket?{query}", server.local_addr());
    let mut request = url.into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Origin", origin.parse().unwrap());
    let stream = TcpStream::connect(server.local_addr()).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    let (mut ws, _) = tungstenite::client(request, stream).unwrap();
    let hello = handshake();
    ws.send(Message::binary(hello)).unwrap();
    assert_eq!(receive(&mut ws, 1), [1, 5, 0, 0, 0]);
    receive(&mut ws, 2);
    receive(&mut ws, 4);
    let mut tick = vec![2, 0, 2];
    tick.extend(1f64.to_le_bytes());
    tick.extend(2f64.to_le_bytes());
    tick.push(0);
    ws.send(Message::binary(tick.clone())).unwrap();
    let frame = receive(&mut ws, 5);
    assert_eq!(frame[16], 1);
    receive(&mut ws, 34);
    ws.send(Message::binary(vec![3, 1, 0, 0, 0])).unwrap();
    receive(&mut ws, 4);
    ws.send(Message::binary(tick.clone())).unwrap();
    assert_eq!(receive(&mut ws, 5)[16], 1);
    // A background sender wakes a sleeping page even when no input is due.
    let address = receive_addr.recv_timeout(Duration::from_secs(2)).unwrap();
    address.send(String::from("World")).unwrap();
    receive(&mut ws, 4);
    ws.send(Message::binary(tick)).unwrap();
    let frame = receive(&mut ws, 5);
    let text: Vec<_> = "World".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert!(frame.windows(text.len()).any(|s| s == text));
}

fn paint(dom: &mut Dom, items: &[Draw]) -> Vec<Vec<u8>> {
    dom.begin(Color::WHITE);
    for item in items {
        dom.draw(item)
    }
    dom.end();
    dom.messages.drain(..).map(|m| m.0).collect()
}

#[test]
fn same_order_updates_only_changed_content_and_releases_unused_bitmaps() {
    let mut dom = Dom::default();
    dom.size = Size::new(120., 72.);
    let rect = Rect::new(0.1, 0.25, 20., 30.);
    let draw = Draw {
        node: NodeId::default(),
        origin: Point::ZERO,
        transform: Affine::IDENTITY,
        clip: dom.size.into(),
        clips: Default::default(),
        opacity: 1.,
        paint: Paint::Quad {
            rect,
            color: Color::BLACK,
            radius: 0.,
            border: 0.,
            border_color: Color::WHITE,
        },
    };
    let first = paint(&mut dom, std::slice::from_ref(&draw));
    assert_eq!(first[0][16], 1); // Reset
    let same = paint(&mut dom, std::slice::from_ref(&draw));
    assert_eq!(same[0][21], 5); // RetainNode
    let image = Image::rgba(1, 1, [255, 128, 0, 128].as_slice()).unwrap();
    let pic = Draw {
        paint: Paint::Image {
            rect,
            image,
            radius: 0.,
        },
        ..draw.clone()
    };
    let mut items = [draw.clone(), pic];
    let added = paint(&mut dom, &items);
    assert_eq!(&added[0][20..], [128, 64, 0, 128]);
    assert_eq!(added[1][21], 3); // BeginNode, reordered
    items[0].opacity = 0.25;
    items[0].clip = Rect::new(0., 10., 110., 60.);
    items[0].transform = Affine::translate(8., 11.);
    let changed = paint(&mut dom, &items);
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0][21], 24); // KeepNode, with changed child
    // The first child needs a bounded opacity layer in window coordinates.
    // WebKit can cull transformed content inside a zero-size layer in a clip.
    let start = 21 + 13 + 29; // header + KeepNode + BeginNode
    let layer = &changed[0][start..];
    assert_eq!(&layer[..2], &[12, 1]); // PushLayer, hasBounds
    let rect = [0_f32, 10., 110., 60.].map(f32::to_le_bytes);
    assert_eq!(&layer[6..22], rect.as_flattened());
    assert_eq!(layer[38], 14); // PushTransform
    let removed = paint(&mut dom, &items[..1]);
    assert_eq!(removed[0][21], 6); // DropNode
    assert_eq!(removed[0][26], 21); // ReleaseBitmap
}

#[test]
fn truncated_callbacks_and_unbounded_viewports_are_rejected() {
    assert!(Input::parse(&[2, 0, 1]).is_err());
    assert!(Input::parse(&[2, 0, 0, 1, 255, 255, 255, 127]).is_err());
    assert!(viewport(f64::NAN, 12., 1.).is_err());
    assert!(viewport(10., 20., 0.).is_err());
}

#[test]
fn native_composition_is_private_until_commit_and_stale_edits_are_replayed_by_the_client() {
    let mut app = App::new(|ui| {
        let draft = ui.state(String::new());
        ui.text_field(draft).test_id("input").size(120., 30.);
    });
    let mut dom = Dom::default();
    dom.size = app.size();
    app.paint(&mut dom);
    let id = app.find("input").unwrap();
    let field = dom.fields.id(id).unwrap();
    let mut report = |app: &mut App, kind: i32, start: i32, number: i32, text: &str| {
        let inserted: Vec<_> = text.encode_utf16().collect();
        let cb = Callback {
            slot: 19,
            args: vec![
                field as f64,
                kind as f64,
                start as f64,
                0.,
                inserted.len() as f64,
                number as f64,
                1.,
            ],
            strings: if kind == 0 { vec![inserted] } else { vec![] },
        };
        let mut out = vec![];
        dom.fields.report(app, &cb, &mut out).unwrap();
        out
    };
    report(&mut app, 3, 1, 1, "");
    report(&mut app, 0, 0, 2, "中文");
    assert_eq!(app.field(id).unwrap().text, "");
    report(&mut app, 3, 0, 3, "");
    assert_eq!(app.field(id).unwrap().text, "中文");
    // The handler cleared the field after the third report. A fourth,
    // already sent on the old base, must not put the submitted text back.
    assert!(app.edit(id, String::new(), 0..0));
    let sent = report(&mut app, 0, 2, 4, "a");
    assert_eq!(app.field(id).unwrap().text, "");
    let text = sent.iter().find(|m| m.0[0] == 22).unwrap();
    assert_eq!(text.0[5..9], 2i32.to_le_bytes());
    assert_eq!(text.0[9..13], 3i32.to_le_bytes());
}

#[test]
fn interleaved_clipboard_replies_keep_their_owner_and_split_utf16() {
    let mut app = App::new(|_| {});
    let mut board = clipboard::Clipboard::default();
    let mut messages = Vec::new();
    let output = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    for format in [crate::ClipboardFormat::Html, crate::ClipboardFormat::Text] {
        let output = output.clone();
        let reply =
            app.update(|cx| cx.reply(move |_, text| output.borrow_mut().push((format, text))));
        board.read(&mut app, format, Some(reply), &mut messages);
    }
    let id = |index: usize| i32::from_le_bytes(messages[index].0[1..5].try_into().unwrap());
    let mut answer = |index: usize, status, last, data: &[u16]| {
        let mut wire = vec![40, status, u8::from(last), 0];
        wire.extend(id(index).to_le_bytes());
        wire.extend(data.iter().flat_map(|n| n.to_le_bytes()));
        let Input::Clipboard {
            id,
            status,
            last,
            units,
        } = Input::parse(&wire).unwrap()
        else {
            panic!()
        };
        board.answer(&mut app, id, status, last, units).unwrap();
    };
    answer(1, 1, false, &[0xd83d]);
    answer(0, 0, true, &[]);
    answer(1, 1, true, &[0xde00]);
    answer(0, 1, true, &[65]);
    assert_eq!(
        *output.borrow(),
        vec![
            (crate::ClipboardFormat::Html, None),
            (crate::ClipboardFormat::Text, Some("😀".to_owned()))
        ]
    );
}

fn handshake() -> Vec<u8> {
    let mut hello = vec![1, 5, 0, 0, 0, 0, 0];
    for n in [400f64, 200., 800., 400., 2.] {
        hello.extend(n.to_le_bytes());
    }
    hello
}

#[test]
fn an_embedded_host_can_drop_a_failed_page_without_stopping_its_neighbor() {
    assert!(client::html("hello", "x&y").is_err());
    let mut second = Session::accept(
        &handshake(),
        "B",
        |ui| {
            ui.text("page B");
        },
        || {},
    )
    .unwrap();
    let mut first = Session::accept(&handshake(), "A", |_| {}, || {}).unwrap();
    assert!(first.receive(&[2, 0xff]).is_err());
    assert!(first.is_closed());
    first.wake();
    assert!(first.take_messages().is_empty());
    assert_eq!(
        second
            .take_messages()
            .iter()
            .map(|b| b[0])
            .collect::<Vec<_>>(),
        [1, 2, 4]
    );
    second
        .update(|app| {
            let window = app.window();
            app.update(|cx| window.close(cx));
        })
        .unwrap();
    assert!(second.is_closed());
    assert_eq!(second.take_messages().last().unwrap()[0], 11);
}

#[test]
fn a_paste_follows_its_focused_field_across_a_model_rewrite_only() {
    let mut page = Session::accept(
        &handshake(),
        "Form",
        |ui| {
            let value = ui.state(String::from("old"));
            ui.column(|ui| {
                ui.text_field(value).test_id("input").size(160., 24.);
            })
            .on_paste(|_| false);
            ui.text_field(value).test_id("other").size(160., 24.);
        },
        || {},
    )
    .unwrap();
    let id = page.app.find("input").unwrap();
    page.app.focus(Some(id));
    page.present();
    let field = page.dom.fields.id(id).unwrap();
    let style = page
        .take_messages()
        .into_iter()
        .find(|m| m[0] == 21 && m[1..5] == field.to_le_bytes())
        .unwrap();
    assert_ne!(style[7] & 1, 0);
    page.app.edit(id, "new".to_owned(), 0..0);
    page.present();
    page.take_messages();
    let report = |n| {
        Input::Callback(Callback {
            slot: 19,
            args: vec![field as f64, 4., 0., 0., 0., n, 1.],
            strings: vec![],
        })
    };
    page.dispatch(report(1.)).unwrap();
    let requests = page.take_messages();
    let read = requests.iter().find(|m| m[0] == 41).unwrap();
    page.app.focus(page.app.find("other"));
    page.dispatch(report(2.)).unwrap();
    assert!(!page.take_messages().iter().any(|m| m[0] == 41));
    page.dispatch(Input::Clipboard {
        id: i32::from_le_bytes(read[1..5].try_into().unwrap()),
        status: 1,
        last: true,
        units: "late".encode_utf16().collect(),
    })
    .unwrap();
    assert_eq!(page.app.field(id).unwrap().text, "new");
}

#[test]
fn application_messages_are_scoped_to_an_authorized_page() {
    let html = client::html_with_script("app", "unit").unwrap();
    assert!(
        html.find("application.js?t=unit").unwrap() < html.find("fuju_remote.js?t=unit").unwrap()
    );
    assert!(
        !client::html("app", "unit")
            .unwrap()
            .contains("application.js")
    );
    let mut address = None;
    let mut page = Session::accept_with(
        &handshake(),
        "Panel",
        |ui, browser| {
            let port = browser.clone();
            browser
                .set_receiver(ui.inbox(move |_, message: Vec<u8>| port.post(&message).unwrap()))
                .unwrap();
            address = Some(browser);
        },
        || {},
    )
    .unwrap();
    let address = address.unwrap();
    page.take_messages();
    let data = [128, 41, 0, 19, 0, 128, 255];
    page.receive(&data).unwrap();
    assert!(page.take_messages().iter().any(|m| m == &data));
    assert!(address.post(&vec![0; MAX_MESSAGE_BYTES]).is_err());
    assert!(page.receive(&vec![128; MAX_MESSAGE_BYTES + 1]).is_err());
    assert_eq!(
        address.post(b"late").unwrap_err().kind(),
        io::ErrorKind::NotConnected
    );
}

#[test]
fn a_delayed_enter_cannot_submit_a_different_field_or_an_expired_binding() {
    use crate::Shortcut;
    let mut page = Session::accept(
        &handshake(),
        "Draft",
        |ui| {
            let draft = ui.state("a".to_string());
            let active = ui.state(true);
            ui.column(|ui| {
                ui.text_field(draft)
                    .multiline()
                    .test_id("first")
                    .size(100., 40.);
                ui.text_field(draft)
                    .multiline()
                    .test_id("second")
                    .size(100., 40.);
            })
            .capture_shortcut_when(
                Shortcut::logical("Enter", Modifiers::default()),
                active,
                move |cx| {
                    assert_eq!(cx.key_input().unwrap().code, "Enter");
                    draft.set(cx, "sent".into());
                    active.set(cx, false);
                },
            );
        },
        || {},
    )
    .unwrap();
    let first = page.app.find("first").unwrap();
    let second = page.app.find("second").unwrap();
    page.app.focus(Some(first));
    page.present();
    let mut messages = page.take_messages();
    let field = page.dom.fields.id(first).unwrap();
    let reservations = messages.iter().filter(|m| m[0] == 129).count();
    assert_eq!(reservations, 2);
    let key = || Callback {
        slot: 4,
        args: vec![1., 0., 5., 5., 0., 0., field as f64, 1.],
        strings: vec!["Enter".encode_utf16().collect(); 2],
    };
    page.app.focus(Some(second));
    page.callback(key()).unwrap();
    assert_eq!(page.app.field(second).unwrap().text, "a");
    page.app.focus(Some(first));
    page.callback(key()).unwrap();
    assert_eq!(page.app.field(first).unwrap().text, "sent");
    // The declaration changed before the next frame acknowledged the key.
    page.callback(key()).unwrap();
    assert_eq!(page.app.field(first).unwrap().text, "sent");
    page.present();
    messages = page.take_messages();
    assert!(messages.iter().any(|m| m[0] == 129 && m[9..13] == [0; 4]));
    page.callback(key()).unwrap();
    assert_eq!(page.app.field(first).unwrap().text, "sent");
}

#[test]
fn a_background_page_can_process_inbox_work_and_close_without_a_frame() {
    let (send, receive) = std::sync::mpsc::channel();
    let mut session = Session::accept(
        &handshake(),
        "Waiting",
        move |ui| {
            let window = ui.window();
            let port = ui.inbox(move |cx, message: Option<String>| {
                if let Some(title) = message {
                    window.title(cx, title);
                } else {
                    window.close(cx);
                }
            });
            send.send(port).unwrap();
        },
        || {},
    )
    .unwrap();
    session.take_messages(); // No animation tick from the page.
    let port = receive.recv().unwrap();
    for _ in 0..3 {
        port.send(Some("Ready".into())).unwrap();
        session.wake();
        let out = session.take_messages();
        assert_eq!(out.iter().map(|m| m[0]).collect::<Vec<_>>(), [7]);
    }
    port.send(None).unwrap();
    session.wake();
    assert!(session.is_closed());
    assert_eq!(session.take_messages().last().unwrap()[0], 11);
}

#[test]
fn scrolling_moves_retained_runs_under_their_shared_clip_without_sending_text_again() {
    let mut dom = Dom::default();
    dom.size = Size::new(420., 260.);
    let mut lines = (0..4)
        .map(|i| {
            let y = 49. + (i as f32) * 27.;
            Draw {
                node: NodeId::default(),
                origin: Point::new(12., y),
                transform: Affine::translate(12., y),
                clip: Rect::new(3., 29., 384., 167.),
                clips: Default::default(),
                opacity: 1.,
                paint: Paint::Text {
                    origin: Point::ZERO,
                    font: crate::Font::default(),
                    text: format!("Row {i}").into(),
                    width: 28.,
                    color: Color::BLACK,
                },
            }
        })
        .collect::<Vec<_>>();
    let first = paint(&mut dom, &lines);
    let chars = i32::from_le_bytes(first[0][12..16].try_into().unwrap());
    for d in &mut lines {
        d.transform.ty -= 3.25;
        d.origin.y -= 3.25;
    }
    let frame = paint(&mut dom, &lines).pop().unwrap();
    assert_eq!(&frame[12..16], &[0; 4]); // No UTF-16 payload.
    assert_eq!(frame[21], 3);
    assert_eq!(frame[50], 10); // one clip outside all four nodes
    for (i, d) in lines.iter().enumerate() {
        let start = 83 + i * 13;
        assert_eq!(frame[start], 5);
        assert_eq!(&frame[start + 9..start + 13], &d.origin.y.to_le_bytes());
    }
    assert_eq!(&frame[135..137], &[11, 4]); // PopClip, EndNode
    lines[1].paint = lines[0].paint.clone();
    let changed = paint(&mut dom, &lines).pop().unwrap();
    assert_eq!(changed[21], 24);
    assert_eq!(
        i32::from_le_bytes(changed[12..16].try_into().unwrap()),
        chars / 4
    );
}

#[test]
fn a_focused_field_remains_attached_and_clipped_when_scrolled_out_during_composition() {
    let mut page = Session::accept(
        &handshake(),
        "Notes",
        |ui| {
            ui.scroll(|ui| {
                let draft = ui.state("Draft".to_string());
                ui.text_field(draft)
                    .background(Color::WHITE)
                    .size(160., 32.)
                    .test_id("edit");
                ui.column(|_| {}).height(500.);
            })
            .size(180., 106.)
            .test_id("log");
        },
        || {},
    )
    .unwrap();
    let edit = page.app.find("edit").unwrap();
    let scroller = page.app.find("log").unwrap();
    page.app.focus(Some(edit));
    page.present();
    let input = page.dom.fields.id(edit).unwrap();
    page.take_messages();
    page.app.scroll_to(scroller, Point::new(0., 157.25));
    page.present();
    assert!(page.app.field(edit).unwrap().clip.is_empty());
    assert_eq!(page.dom.fields.id(edit), Some(input));
    page.app.scroll_to(scroller, Point::ZERO);
    page.present();
    assert_eq!(page.dom.fields.id(edit), Some(input));
    assert!(!page.take_messages().iter().any(|m| m[0] == 25));
    // Once blurred, an offscreen native field can be released again.
    page.app.focus(None);
    page.app.scroll_to(scroller, Point::new(0., 157.25));
    page.present();
    assert_eq!(page.dom.fields.id(edit), None);
}

#[test]
fn the_accessibility_mirror_moves_in_place_only_after_client_opt_in() {
    fn tree(page: &mut Session) -> (u8, serde_json::Value) {
        page.present();
        let m = page
            .take_messages()
            .into_iter()
            .find(|m| matches!(m[0], 34 | 130))
            .unwrap();
        let units = m[13..]
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>();
        (
            m[0],
            serde_json::from_str(&String::from_utf16(&units).unwrap()).unwrap(),
        )
    }
    for patches in [false, true] {
        let mut hello = handshake();
        if patches {
            hello[6] = 1;
        }
        let mut flags = None;
        let mut page = Session::accept(
            &hello,
            "Log",
            |ui| {
                let show = ui.state(true);
                flags = Some(show);
                ui.scroll(|ui| {
                    ui.show(show, |ui| {
                        ui.text("First row").size(200., 22.);
                    });
                    for i in 0..20 {
                        ui.text(format!("Row {i}")).size(200., 22.);
                    }
                })
                .size(240., 99.)
                .test_id("list");
            },
            || {},
        )
        .unwrap();
        page.app.set_text_system(crate::TestFonts);
        assert_eq!(tree(&mut page).0, 34);
        let id = page.app.find("list").unwrap();
        page.app.scroll_to(id, Point::new(0., 3.25));
        let (tag, moved) = tree(&mut page);
        if !patches {
            assert_eq!(tag, 34);
            assert!(moved.to_string().contains("First row"));
            continue;
        }
        assert_eq!(tag, 130);
        assert_eq!(moved["shift"].as_array().unwrap().len(), 1);
        assert!(!moved.to_string().contains("Row 19"));
        let show = flags.unwrap();
        page.app.update(|cx| show.set(cx, false));
        let (_, removed) = tree(&mut page);
        assert!(!removed["remove"].as_array().unwrap().is_empty());
        let old = removed["remove"].clone();
        page.app.update(|cx| show.set(cx, true));
        let (_, added) = tree(&mut page);
        assert!(added["set"].to_string().contains("First row"));
        assert!(!added["order"].as_array().unwrap().is_empty());
        assert!(!added.to_string().contains(old[0].as_str().unwrap()));
        page.receive(&[3, 1, 0, 0, 0]).unwrap();
        assert_eq!(tree(&mut page).0, 34);
    }
}

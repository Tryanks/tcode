use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use async_channel::Sender;
use fuju::{Ui, remote::Browser};
use serde_json::{Value, json};
use tcode_client::speech::{Capture, Microphone, Opening, SpeechError, Unavailable};
use tcode_ui::session::{Page, SystemRequest};

#[derive(Clone)]
pub(crate) struct Bridge(Rc<Channel>);

struct Channel {
    browser: Browser,
    secure: bool,
    next: Cell<u32>,
    active: RefCell<HashMap<u32, Transfer>>,
}

enum Transfer {
    Image {
        bytes: Vec<u8>,
        done: Sender<Result<Vec<u8>, String>>,
    },
    Microphone {
        opened: Sender<Result<u32, SpeechError>>,
        audio: Sender<Result<Vec<f32>, SpeechError>>,
    },
}

struct Request {
    id: u32,
    channel: Rc<Channel>,
}

impl Drop for Request {
    fn drop(&mut self) {
        if self.channel.active.borrow_mut().remove(&self.id).is_some() {
            let _ = self.channel.send(json!({"type":"cancel","id":self.id}));
        }
    }
}

impl Channel {
    fn send(&self, message: Value) -> Result<(), String> {
        self.browser
            .post(&serde_json::to_vec(&message).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())
    }

    fn receive(&self, kind: u8, id: u32, body: &[u8]) {
        let mut active = self.active.borrow_mut();
        let Some(transfer) = active.get_mut(&id) else {
            return;
        };
        match transfer {
            Transfer::Image { bytes, done } => {
                let result = match kind {
                    1 if bytes.len() + body.len() <= 128 << 20 => {
                        bytes.extend_from_slice(body);
                        return;
                    }
                    2 => Ok(std::mem::take(bytes)),
                    3 => Err(String::from_utf8_lossy(body).into_owned()),
                    _ => Err("Invalid image transfer or file too large".into()),
                };
                let _ = done.try_send(result);
            }
            Transfer::Microphone { opened, audio } => {
                let error = match kind {
                    4 if let Ok(sample_rate) = body.try_into().map(u32::from_le_bytes)
                        && (8000..=384000).contains(&sample_rate) =>
                    {
                        let _ = opened.try_send(Ok(sample_rate));
                        return;
                    }
                    5 if body.len().is_multiple_of(4) => {
                        let samples = body
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .copied()
                            .map(f32::from_le_bytes)
                            .collect();
                        if audio.try_send(Ok(samples)).is_ok() {
                            return;
                        }
                        SpeechError::Input("Microphone buffer full".into())
                    }
                    6 => match body {
                        b"NotAllowedError" | b"SecurityError" => SpeechError::PermissionDenied,
                        b"NotFoundError" | b"OverconstrainedError" => SpeechError::NoInputDevice,
                        b"Unsupported" => SpeechError::Unsupported,
                        _ => SpeechError::Input(String::from_utf8_lossy(body).into_owned()),
                    },
                    _ => SpeechError::Input("Invalid microphone response".into()),
                };
                if opened.try_send(Err(error.clone())).is_err() {
                    let _ = audio.force_send(Err(error));
                }
                let _ = self.send(json!({"type":"cancel","id":id}));
            }
        }
        active.remove(&id);
    }
}

impl Bridge {
    pub fn new(browser: Browser, secure: bool) -> Self {
        Self(Rc::new(Channel {
            browser,
            secure,
            next: Cell::new(1),
            active: RefCell::new(HashMap::new()),
        }))
    }

    pub fn listen(&self, ui: &mut Ui, page: Page) {
        let channel = self.0.clone();
        let receiver = ui.inbox(move |cx, packet: Vec<u8>| {
            let [kind, a, b, c, d, body @ ..] = packet.as_slice() else {
                return;
            };
            if *kind == 7 {
                if let Ok(tag) = std::str::from_utf8(body) {
                    page.event(cx, |_, cx| cx.notification_clicked(tag));
                }
            } else {
                channel.receive(*kind, u32::from_le_bytes([*a, *b, *c, *d]), body);
            }
        });
        if let Err(error) = self.0.browser.set_receiver(receiver) {
            log::warn!("Browser channel unavailable: {error}");
        }
    }

    pub fn navigation(&self, saved: Option<Value>) -> tcode_ui::NavigationStore {
        let channel = self.0.clone();
        tcode_ui::NavigationStore::Window {
            saved,
            save: Rc::new(move |value| {
                if let Err(error) = channel.send(json!({"type":"navigation","value":value})) {
                    log::warn!("Could not save the browser navigation: {error}");
                }
            }),
        }
    }

    pub fn system(&self, request: SystemRequest) {
        let message = match request {
            SystemRequest::Url(url) => json!({"type":"open","url":url}),
            SystemRequest::Bell => json!({"type":"bell"}),
            SystemRequest::Notify(n) => {
                json!({"type":"notify","tag":n.tag.as_str(),"title":n.title.as_str(),"body":n.body.as_str()})
            }
            SystemRequest::Withdraw(tag) => json!({"type":"withdraw","tag":tag.as_str()}),
            SystemRequest::Haptic(_) => json!({"type":"haptic"}),
            SystemRequest::Reveal(_) | SystemRequest::Open(_) => return,
        };
        if let Err(error) = self.0.send(message) {
            log::warn!("Browser action failed: {error}");
        }
    }

    fn start(&self, transfer: Transfer, mut message: Value) -> Result<Request, String> {
        let id = self.0.next.get();
        self.0.next.set(id.wrapping_add(1));
        message["id"] = json!(id);
        self.0.send(message)?;
        self.0.active.borrow_mut().insert(id, transfer);
        Ok(Request {
            id,
            channel: self.0.clone(),
        })
    }

    pub async fn download(&self, url: String) -> Result<Vec<u8>, String> {
        let (done, reply) = async_channel::bounded(1);
        let _request = self.start(
            Transfer::Image {
                bytes: Vec::new(),
                done,
            },
            json!({"type":"image","url":url}),
        )?;
        reply.recv().await.map_err(|e| e.to_string())?
    }
}

impl Microphone for Bridge {
    fn availability(&self) -> Result<(), Unavailable> {
        if self.0.secure {
            Ok(())
        } else {
            Err(Unavailable::InsecurePage)
        }
    }
    fn open(&self) -> Opening {
        let bridge = self.clone();
        Box::pin(async move {
            let (opened, opening) = async_channel::bounded(1);
            let (audio, heard) = async_channel::bounded(128);
            let request = bridge
                .start(
                    Transfer::Microphone { opened, audio },
                    json!({"type":"microphone"}),
                )
                .map_err(SpeechError::Input)?;
            let sample_rate = opening
                .recv()
                .await
                .map_err(|e| SpeechError::Input(e.to_string()))??;
            Ok(Capture {
                sample_rate,
                audio: heard,
                stream: Box::new(request),
            })
        })
    }
}

#[test]
fn a_slow_recognizer_gets_an_error_instead_of_a_truncated_recording() {
    use futures_lite::future::{block_on, poll_once};

    let mut hello = vec![1, 5, 0, 0, 0, 0, 0];
    for n in [800_f64, 600., 800., 600., 1.] {
        hello.extend(n.to_le_bytes());
    }
    let mut opening = None;
    let mut tab = fuju::remote::Session::accept_with(
        &hello,
        "Recorder",
        |ui, browser| {
            let bridge = Bridge::new(browser, true);
            let page = Page::attach(ui);
            bridge.listen(ui, page);
            opening = Some(bridge.open());
        },
        || {},
    )
    .unwrap();
    let mut opening = opening.unwrap();
    assert!(block_on(poll_once(&mut opening)).is_none());
    let request = tab
        .take_messages()
        .into_iter()
        .find(|message| message.first() == Some(&128))
        .unwrap();
    let request: Value = serde_json::from_slice(&request[1..]).unwrap();
    assert_eq!(request["type"], "microphone");
    let id = u32::try_from(request["id"].as_u64().unwrap()).unwrap();
    let mut send = |kind, bytes: [u8; 4]| {
        let mut packet = vec![128, kind];
        packet.extend(id.to_le_bytes());
        packet.extend(bytes);
        tab.receive(&packet).unwrap();
    };
    send(4, 48000_u32.to_le_bytes());
    let recording = block_on(poll_once(opening)).unwrap().unwrap();
    for _ in 0..=recording.audio.capacity().unwrap() {
        send(5, 0.25_f32.to_le_bytes());
    }
    assert!(recording.audio.is_closed());
    let last = std::iter::from_fn(|| recording.audio.try_recv().ok()).last();
    assert!(matches!(last, Some(Err(SpeechError::Input(_)))));
}

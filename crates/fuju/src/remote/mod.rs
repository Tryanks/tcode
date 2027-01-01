//! Serve a Rust UI with the Tryanks.Fuju.Web v5 DOM client. No WebAssembly,
//! graphics device or native window is needed. The server lays out the tree
//! with its installed fonts. The browser paints spans and owns text composition.
//!
//! ```no_run
//! let server = fuju::remote::Server::start("127.0.0.1:0", "Example", |ui| {
//!     ui.text("Hello from Rust");
//! })?;
//! println!("{}", server.url());
//! std::thread::park();
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! Each page gets a fresh application. State persists until the socket closes.
//! Use the URL locally. It contains a temporary access token and the transport
//! is plain HTTP. This host serves a single surface per page.

mod accessibility;
mod browser;
pub use browser::{
    Browser, BrowserFile, FileDrop, FileKind, FileReader, FileWriter, PickOptions, PickerFeatures,
};
pub mod client;
mod clipboard;
mod fields;
mod frame;
mod http;
mod session;
mod wire;

pub use http::{PageAssets, Server};
use mio::{Events, Interest, Poll, Token, Waker};
use std::{io, net::TcpStream, sync::Arc, time::Duration};
use tungstenite::{
    Error as WsError, Message, WebSocket,
    protocol::{Role, WebSocketConfig},
};

use crate::{App, Button, Cursor, Event, Modifiers, Point, PointerKind, Size, Touch, Ui};
use accessibility::Mirror;
use frame::Dom;
use wire::{Bytes, Callback, Input, VERSION, WINDOW, byte_offset, invalid, viewport};

const SOCKET: Token = Token(0);
const WAKE: Token = Token(1);

fn serve_page(
    stream: TcpStream,
    tail: Vec<u8>,
    title: &str,
    fonts: &[(crate::Typeface, String)],
    build: &impl Fn(&mut Ui, Browser),
) -> io::Result<()> {
    stream.set_nonblocking(true)?;
    let mut poll = Poll::new()?;
    let mut events = Events::with_capacity(4);
    let mut stream = mio::net::TcpStream::from_std(stream);
    let mut interest = Interest::READABLE;
    poll.registry().register(&mut stream, SOCKET, interest)?;
    let waker = Arc::new(Waker::new(poll.registry(), WAKE)?);
    let config = WebSocketConfig::default()
        .read_buffer_size(8192)
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES))
        .max_write_buffer_size(128 * 1024 * 1024);
    let mut socket = WebSocket::from_partially_read(stream, tail, Role::Server, Some(config));
    let mut page: Option<Session> = None;
    loop {
        if events.iter().any(|e| e.token() == WAKE)
            && let Some(page) = &mut page
        {
            page.wake();
            if page.send_and_close_if_ended(&mut socket)? {
                return Ok(());
            }
        }
        // Drain readiness, including an initial message coalesced with Upgrade.
        loop {
            let input = match socket.read() {
                Ok(Message::Binary(bytes)) => bytes,
                Ok(Message::Close(_)) => {
                    let _ = socket.flush();
                    return Ok(());
                }
                Ok(Message::Ping(_) | Message::Pong(_)) => continue,
                Ok(_) => return Err(invalid()),
                Err(WsError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(io::Error::other(e)),
            };
            if let Some(p) = &mut page {
                p.receive(&input)?;
            } else {
                let waker = waker.clone();
                page = Some(Session::accept_with_fonts(
                    &input,
                    title,
                    fonts,
                    build,
                    move || {
                        let _ = waker.wake();
                    },
                )?);
            }
            if let Some(page) = &mut page
                && page.send_and_close_if_ended(&mut socket)?
            {
                return Ok(());
            }
        }
        let needed = if pending(socket.flush())? {
            Interest::READABLE | Interest::WRITABLE
        } else {
            Interest::READABLE
        };
        if needed != interest {
            interest = needed;
            poll.registry()
                .reregister(socket.get_mut(), SOCKET, interest)?;
        }
        let timeout = page.is_none().then_some(Duration::from_secs(8));
        match poll.poll(&mut events, timeout) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
            Ok(()) if page.is_none() && events.is_empty() => {
                return Err(io::ErrorKind::TimedOut.into());
            }
            Ok(()) => {}
        }
    }
}

fn pending(r: tungstenite::Result<()>) -> io::Result<bool> {
    match r {
        Ok(()) => Ok(false),
        Err(WsError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => Ok(true),
        Err(e) => Err(io::Error::other(e)),
    }
}

fn preferences(flags: i32) -> crate::Preferences {
    crate::Preferences {
        colors: if flags & 16 != 0 {
            crate::ColorScheme::Dark
        } else {
            crate::ColorScheme::Light
        },
        high_contrast: flags & 32 != 0,
        reduce_motion: flags & 64 != 0,
    }
}

/// The largest incoming binary WebSocket message the page host accepts.
pub const MAX_MESSAGE_BYTES: usize = 128 * 1024;

/// One connected DOM page. Keep the session on the UI thread which
/// accepted it. Other threads may use [crate::Addr] to schedule work.
/// A transport must deliver complete binary messages in order.
pub struct Session {
    title: String,
    ended: bool,
    app: App,
    dom: Dom,
    mirror: Mirror,
    requested: bool,
    cursor: Cursor,
    delayed: Option<std::time::Instant>,
    caret: Option<(crate::Rect, u8)>,
    clipboard: clipboard::Clipboard,
    services: Arc<browser::Services>,
}

impl Session {
    fn new(
        mut app: App,
        title: &str,
        client: (Size, f32, i32, String),
        services: Arc<browser::Services>,
        fonts: &[(crate::Typeface, String)],
    ) -> Self {
        let (size, scale, features, language) = client;
        if features & 2 != 0 {
            app.set_editing_convention(crate::EditingConvention::Apple);
        }
        app.set_language(language);
        app.update_window(|info| {
            info.preferences = preferences(features);
            info.size = size;
            info.scale = scale;
        });
        let mut dom = Dom::new(features);
        dom.size = size;
        let mut hello = Bytes(vec![1]);
        hello.short(VERSION);
        hello.short(fonts.len() as u16);
        for (face, url) in fonts {
            let weights = face.variable_weights();
            let (lo, hi) = weights.unwrap_or_default();
            hello.string(face.family());
            hello.string(url);
            hello.byte(weights.is_some().into());
            hello.floats([lo, hi]);
            hello.short(face.weight());
            hello.byte(face.italic().into());
        }
        dom.messages.push(hello);
        let mut window = Bytes::message(2, WINDOW);
        window.byte(1);
        window.floats([size.width, size.height]);
        window.string(title);
        dom.messages.push(window);
        let mut page = Self {
            title: title.to_owned(),
            ended: false,
            app,
            dom,
            mirror: Mirror::new(features),
            requested: false,
            cursor: Cursor::Default,
            delayed: None,
            caret: None,
            clipboard: Default::default(),
            services,
        };
        page.request();
        page
    }
    fn send_and_close_if_ended(
        &mut self,
        socket: &mut WebSocket<mio::net::TcpStream>,
    ) -> io::Result<bool> {
        for bytes in self.take_messages() {
            // WouldBlock leaves the frame queued in tungstenite.
            pending(socket.write(Message::Binary(bytes.into())))?;
        }
        if self.ended {
            let _ = socket.close(None);
        }
        Ok(self.ended)
    }
    fn request(&mut self) {
        if self.requested {
            return;
        }
        self.requested = true;
        self.delayed = None;
        let mut msg = Bytes::message(4, WINDOW);
        msg.float(0.);
        self.dom.messages.push(msg);
    }
    fn schedule(&mut self) {
        if self.ended || self.requested {
            return;
        }
        let Some(delay) = self.app.next_wake() else {
            return;
        };
        if delay.is_zero() {
            return self.request();
        }
        let delay = delay.min(Duration::from_secs(86400));
        let at = std::time::Instant::now() + delay;
        if self.delayed.is_some_and(|old| old <= at) {
            return;
        }
        self.delayed = Some(at);
        let mut msg = Bytes::message(4, WINDOW);
        msg.float((delay.as_secs_f32() * 1000.).max(1.));
        self.dom.messages.push(msg);
    }
    fn present(&mut self) {
        self.app.tick();
        self.dom.focused = self.app.focused();
        self.app.paint_current(&mut self.dom);
        self.dom
            .fields
            .sync_shortcuts(&self.app, &mut self.dom.messages);
        self.dom
            .fields
            .sync_focus(self.app.focused(), &mut self.dom.messages);
        // Custom editors without a native field use the page's hidden input.
        let caret = self.app.caret().filter(|_| {
            self.app
                .focused()
                .and_then(|id| self.dom.fields.id(id))
                .is_none()
        });
        let caret = caret.map(|c| {
            (
                c,
                fields::purpose(self.app.input_purpose().unwrap_or_default()),
            )
        });
        if self.caret != caret {
            self.caret = caret;
            let mut m = Bytes::message(9, WINDOW);
            m.byte(caret.is_some().into());
            let (rect, purpose) = caret.unwrap_or_default();
            m.byte(purpose);
            m.rect(rect);
            self.dom.messages.push(m);
        }
        self.mirror.sync(
            self.app.semantics(),
            &self.dom.fields,
            self.dom.size,
            &self.title,
            &mut self.dom.messages,
        );
    }
    fn dispatch(&mut self, input: Input) -> io::Result<bool> {
        match input {
            Input::Hello(..) => return Err(invalid()),
            Input::Other => {}
            Input::Application(data) => {
                self.services.deliver(data);
                self.app.flush();
            }
            Input::Features(bits) => self.services.set_features(bits),
            Input::Service(response) => {
                self.services.answer(response)?;
                // A pending file read can now request the next chunk.
                // Browser animation frames may be paused in background tabs.
                self.app.flush();
            }
            Input::Language(language) => self.app.set_language(language),
            Input::Clipboard {
                id,
                status,
                last,
                units,
            } => {
                self.clipboard
                    .answer(&mut self.app, id, status, last, units)?;
            }
            Input::Refused => {
                self.dom.reset = true;
                self.mirror.reset();
                self.request();
            }
            Input::Sync(serial) => {
                // A pointer or Tab may have created a field. Apply the focus
                // before releasing keys the client has held in the meantime.
                if self.app.needs_frame() {
                    self.present()
                }
                self.dom
                    .fields
                    .sync_focus(self.app.focused(), &mut self.dom.messages);
                self.dom.messages.push(Bytes::message(26, serial));
            }
            Input::Callback(c) => {
                if c.slot == 19 {
                    if self
                        .dom
                        .fields
                        .report(&mut self.app, &c, &mut self.dom.messages)?
                    {
                        self.paste();
                    }
                    self.request();
                } else if c.slot == 21 {
                    self.services
                        .file_drag(&mut self.app, &c.args, &mut self.dom.messages)?;
                } else if !matches!(c.slot, 0..=6 | 10 | 13..=16 | 20) {
                    return Ok(true);
                } else if c.args.first() != Some(&f64::from(WINDOW)) {
                    return Err(invalid());
                } else if !self.callback(c)? {
                    return Ok(false);
                }
            }
        }
        if let Some(text) = self.app.take_clipboard() {
            self.clipboard
                .write(&mut self.app, text, None, None, &mut self.dom.messages);
        }
        let cursor = self.app.cursor();
        if self.cursor != cursor {
            self.cursor = cursor;
            let mut msg = Bytes::message(8, WINDOW);
            msg.byte(cursor as u8);
            self.dom.messages.push(msg);
        }
        self.apply_requests();
        self.schedule();
        Ok(true)
    }

    fn paste(&mut self) {
        if !self
            .app
            .event(Event::TextCommand(crate::TextCommand::Paste))
        {
            self.clipboard.read(
                &mut self.app,
                crate::ClipboardFormat::Text,
                None,
                &mut self.dom.messages,
            );
        }
    }

    fn apply_requests(&mut self) {
        use crate::WindowRequest;
        for request in self.app.take_window_requests() {
            match request {
                WindowRequest::ReadClipboard { format, reply } => {
                    self.clipboard
                        .read(&mut self.app, format, Some(reply), &mut self.dom.messages)
                }
                WindowRequest::WriteClipboardPng { png, reply } => {
                    self.clipboard
                        .write_png(&mut self.app, png, reply, &mut self.dom.messages);
                }
                WindowRequest::WriteClipboard { text, html, reply } => {
                    self.clipboard
                        .write(&mut self.app, text, html, reply, &mut self.dom.messages)
                }
                WindowRequest::Title(title) => {
                    self.title = title;
                    let mut msg = Bytes::message(7, WINDOW);
                    msg.string(&self.title);
                    self.dom.messages.push(msg);
                    self.request();
                }
                WindowRequest::Fullscreen(value) => {
                    let mut msg = Bytes::message(13, WINDOW);
                    msg.byte(if value { 3 } else { 0 });
                    self.dom.messages.push(msg);
                }
                WindowRequest::RequestClose if !self.app.allow_close() => {}
                WindowRequest::Close | WindowRequest::RequestClose => {
                    let mut bye = Bytes(vec![11]);
                    bye.string("The application closed this page.");
                    self.dom.messages.push(bye);
                    self.ended = true;
                    return;
                }
                WindowRequest::Redraw => self.request(),
                WindowRequest::Focus | WindowRequest::ShowKeyboard(_) | WindowRequest::Host(_) => {}
            }
        }
    }
    fn callback(&mut self, c: Callback) -> io::Result<bool> {
        let a = &c.args;
        let input = match (c.slot, a.len()) {
            (0, 2) => {
                if self.requested || self.delayed.is_some() {
                    self.requested = false;
                    self.delayed = None;
                    self.present();
                }
                return Ok(true);
            }
            (1, 6) => {
                let (size, scale) = viewport(a[1], a[2], a[5])?;
                self.dom.size = size;
                self.app.resize(size, scale);
                return Ok(true);
            }
            (2, 9) => {
                let position = Point::new(a[6] as f32, a[7] as f32);
                let button = match a[4] as i32 {
                    1 => Button::Primary,
                    2 => Button::Secondary,
                    3 => Button::Middle,
                    x => Button::Other(x as u16),
                };
                let modifiers = modifiers(a[8]);
                let device = match a[3] as i32 {
                    0 => PointerKind::Mouse,
                    1 => PointerKind::Touch,
                    2 => PointerKind::Pen,
                    _ => return Err(invalid()),
                };
                if device != PointerKind::Mouse && a[4] <= 1. {
                    let phase = match a[1] as i32 {
                        0 => Touch::Move,
                        1 => Touch::Start,
                        2 => Touch::End,
                        3 => return Ok(true),
                        4 => Touch::Cancel,
                        _ => return Err(invalid()),
                    };
                    self.app.contact(
                        a[2] as u64,
                        device,
                        phase,
                        position,
                        std::time::Instant::now(),
                    );
                    return Ok(true);
                }
                let event = match a[1] as i32 {
                    0 => Event::PointerMove(position),
                    1 => Event::PointerDown {
                        position,
                        button,
                        modifiers,
                    },
                    2 => Event::PointerUp {
                        position,
                        button,
                        modifiers,
                    },
                    3 => Event::PointerLeave,
                    4 => Event::PointerCancel,
                    _ => return Err(invalid()),
                };
                if matches!(event, Event::PointerMove(_)) && self.app.modifiers() != modifiers {
                    self.app.event(Event::ModifiersChanged(modifiers));
                }
                self.app.pointer_event(device, a[5] as u8, event);
                return Ok(true);
            }
            (20, 6) => {
                let phase = match a[1] as i32 {
                    0 => Touch::Start,
                    1 => Touch::Move,
                    2 => Touch::End,
                    3 => Touch::Cancel,
                    _ => return Err(invalid()),
                };
                Event::Pinch {
                    phase,
                    center: Point::new(a[2] as f32, a[3] as f32),
                    scale: a[4] as f32,
                    rotation: (a[5] as f32).to_radians(),
                }
            }
            (3, 8) => {
                let position = Point::new(a[1] as f32, a[2] as f32);
                let unit = match a[5] as i32 {
                    1 => Point::new(16., 16.),
                    2 => Point::new(self.dom.size.width, self.dom.size.height),
                    _ => Point::new(1., 1.),
                };
                self.app.wheel(
                    position,
                    Point::new(a[3] as f32 * unit.x, a[4] as f32 * unit.y),
                    modifiers(a[7]),
                    a[6] != 0.,
                    None,
                );
                return Ok(true);
            }
            (4, 6 | 8) if c.strings.len() == 2 => {
                let key = String::from_utf16_lossy(&c.strings[1]);
                let modifiers = modifiers(a[4]);
                let down = a[1] == 0.;
                let primary = modifiers.ctrl || modifiers.meta;
                let input = crate::KeyInput {
                    code: String::from_utf16_lossy(&c.strings[0]),
                    unmodified: None,
                    ime_action: None,
                    text: (down && !primary && key.chars().count() == 1).then(|| key.clone()),
                    key,
                    modifiers,
                    down,
                    repeat: a[5] != 0.,
                };
                let key = &input.key;
                // A delayed reservation can only be used on the same focused
                // field and with the same active set of capture handlers.
                if a.len() == 8 {
                    self.app.flush();
                    let Some(id) = self.app.focused() else {
                        return Ok(true);
                    };
                    if self.dom.fields.id(id) != Some(a[6] as i32) {
                        return Ok(true);
                    }
                    if a[7] != 0. {
                        if self
                            .dom
                            .fields
                            .accepts_shortcut(&self.app, id, a[7] as i32, &input)
                        {
                            self.app.key_input(input);
                        }
                        return Ok(true);
                    }
                    // The browser could already have edited an older view of
                    // the field. Never apply a newly enabled capture to it.
                    if down
                        && self
                            .app
                            .captured_shortcuts(id)
                            .iter()
                            .any(|k| k.matches_press(&input, self.app.editing_convention()))
                    {
                        return Ok(true);
                    }
                }
                // Browser editing keys have already acted locally. Reapplying
                // them in the Rust editor would delete or insert twice.
                let command = self.app.editing_convention().command(key, modifiers);
                let paste = command == Some(crate::TextCommand::Paste);
                if let Some(id) = self.app.focused()
                    && self.dom.fields.id(id).is_some()
                {
                    let shortcut = primary && command.is_none();
                    let submit = key == "Enter" && self.app.field(id).is_some_and(|f| !f.multiline);
                    if !(matches!(key.as_str(), "Tab" | "Escape")
                        || shortcut
                        || submit
                        || key.starts_with('F') && key.len() > 1)
                    {
                        return Ok(true);
                    }
                }
                let focus = self.app.focused();
                let handled = self.app.key_input(input);
                if handled || !down || focus != self.app.focused() {
                    return Ok(true);
                }
                if paste {
                    self.clipboard.read(
                        &mut self.app,
                        crate::ClipboardFormat::Text,
                        None,
                        &mut self.dom.messages,
                    );
                    return Ok(true);
                }
                match command {
                    Some(crate::TextCommand::Cut) => Event::Cut,
                    Some(crate::TextCommand::Copy) => Event::Copy,
                    _ => return Ok(true),
                }
            }
            (5, 5) if c.strings.len() == 1 => {
                let text = String::from_utf16_lossy(&c.strings[0]);
                match a[1] as i32 {
                    0 => Event::Text(text),
                    4 => {
                        self.paste();
                        return Ok(true);
                    }
                    1 | 3 => Event::Preedit {
                        text: String::new(),
                        selection: None,
                    },
                    2 => {
                        let s = a[3] as usize;
                        let end = s.saturating_add(a[4] as usize);
                        let selection = byte_offset(&text, s)
                            .zip(byte_offset(&text, end))
                            .map(|(s, e)| s..e);
                        Event::Preedit { text, selection }
                    }
                    _ => return Err(invalid()),
                }
            }
            (6, 2) => Event::WindowFocus(a[1] != 0.),
            (10, 2) => {
                self.app
                    .update_window(|w| w.preferences = preferences(a[1] as i32));
                return Ok(true);
            }
            (13, 1) => return Ok(!self.app.allow_close()),
            (14, 9) => {
                let insets = |i: usize| {
                    crate::Edges::new(
                        a[i + 3] as f32,
                        a[i] as f32,
                        a[i + 1] as f32,
                        a[i + 2] as f32,
                    )
                };
                self.app.update_window(|w| {
                    w.safe_area = insets(1);
                    w.keyboard = insets(5);
                });
                return Ok(true);
            }
            (16, 2) => {
                self.app.update_window(|w| w.fullscreen = a[1] == 3.);
                return Ok(true);
            }
            (15, 5) => {
                self.mirror.action(
                    &mut self.app,
                    a[1] as i32,
                    a[2] as i32,
                    a[3] as i32,
                    c.strings.first().map(Vec::as_slice),
                );
                return Ok(true);
            }
            (0..=6 | 10 | 13..=16 | 20, _) => return Err(invalid()),
            _ => return Ok(true),
        };
        self.app.event(input);
        Ok(true)
    }
}

fn modifiers(bits: f64) -> Modifiers {
    let n = bits as u32;
    Modifiers {
        shift: n & 1 != 0,
        ctrl: n & 2 != 0,
        alt: n & 4 != 0,
        meta: n & 8 != 0,
    }
}

#[cfg(test)]
mod tests;

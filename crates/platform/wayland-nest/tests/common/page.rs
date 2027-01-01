use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;

use gtk::prelude::*;
use rustix::io::{FdFlags, fcntl_setfd};
use wayland_nest::{Crop, Event, Nest, Placement, ViewId, evdev_key, modifier, run_gtk};
use webkit2gtk::WebViewExt as _;

use super::{HEIGHT, Session, WIDTH};

pub const VIEW: ViewId = ViewId(0);
pub const BACKGROUND: [u8; 3] = [0, 128, 0];

pub const PAGE: &str = r#"<!doctype html>
<style>
  html, body { margin: 0; background: rgb(0, 128, 0); }
  @media (min-resolution: 2dppx) {
    body::after { content: ""; position: fixed; right: 0; bottom: 0; background: blue; width: 24px; height: 24px; }
  }
  select { position: absolute; left: 10px; top: 10px; width: 150px; height: 28px; }
  #file { position: absolute; left: 10px; top: 400px; }
  #field { position: absolute; left: 10px; top: 200px; width: 300px; height: 28px; }
</style>
<select><option>one</option><option>two</option><option>three</option>
<option>four</option><option>five</option><option>six</option></select>
<input id="file" type="file">
<input id="field">
<script>
  const state = { value: "", composed: [], keys: [] };
  const report = () => {
    state.active = document.activeElement.tagName;
    document.title = JSON.stringify(state);
  };
  const field = document.getElementById("field");
  field.addEventListener("focus", report);
  field.addEventListener("input", () => { state.value = field.value; report(); });
  field.addEventListener("compositionupdate", (e) => { state.composed.push(e.data); report(); });
  field.addEventListener("keydown", (e) => { state.keys.push(e.key); report(); });
  report();
</script>"#;

pub struct Page {
    pub session: Session,
    pub nest: Nest,
    pub window: gtk::Window,
    pub webview: webkit2gtk::WebView,
    titles: async_channel::Receiver<()>,
    events: async_channel::Receiver<Event>,
    gtk: Pin<Box<dyn Future<Output = Infallible>>>,
    pub clipboard: Option<String>,
}

pub fn place(nest: &Nest, scale: i32, opacity: f32) {
    nest.place(
        VIEW,
        Some(Placement {
            width: WIDTH,
            height: HEIGHT,
            crop: Crop {
                x: 0,
                y: 0,
                width: WIDTH as i32,
                height: HEIGHT as i32,
            },
            scale,
            opacity,
        }),
    );
}

impl Page {
    pub fn open() -> Self {
        let session = Session::start();
        fcntl_setfd(std::io::stdout(), FdFlags::CLOEXEC).unwrap();
        fcntl_setfd(std::io::stderr(), FdFlags::CLOEXEC).unwrap();
        // SAFETY: the session's connection and surface outlive the test.
        let nest = unsafe { Nest::start(session.display()) }.expect("start the nest");
        nest.start_gtk().expect("start GTK on the nest");
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title(&VIEW.title());
        window.set_decorated(false);
        let webview = webkit2gtk::WebView::new();
        wayland_nest::redraw_webkit_on_scale_change(&webview);
        let (title_changed, titles) = async_channel::unbounded();
        webview.connect_title_notify(move |_| {
            let _ = title_changed.try_send(());
        });
        window.add(&webview);
        // SAFETY: as above.
        unsafe { nest.attach(VIEW, session.surface()) };
        place(&nest, 1, 1.);
        window.show_all();
        nest.focus(Some(VIEW));
        let events = nest.events();
        let mut page = Page {
            session,
            nest,
            window,
            webview,
            titles,
            events,
            gtk: Box::pin(run_gtk()),
            clipboard: None,
        };
        let (ready, mapped) = async_channel::bounded(1);
        gtk::glib::idle_add_local_once(move || {
            let _ = ready.try_send(());
        });
        drive(&mut page.gtk, mapped.recv()).expect("GTK is driving the preview");
        page.webview.load_html(PAGE, None);
        page.until_shown("the page", WIDTH - 1, HEIGHT - 1, |shown| {
            shown == BACKGROUND
        });
        page
    }

    pub fn click(&self, x: u32, y: u32) {
        use wayland_nest::Pointer;
        const BTN_LEFT: u32 = 0x110;
        self.nest.pointer(
            VIEW,
            Pointer::Move {
                x: x.into(),
                y: y.into(),
            },
        );
        for pressed in [true, false] {
            self.nest.pointer(
                VIEW,
                Pointer::Button {
                    button: BTN_LEFT,
                    pressed,
                },
            );
        }
    }

    pub fn focus_field(&mut self) {
        self.click(100, 214);
        while !matches!(
            self.turn("the field taking text"),
            Some(Event::TextInput { caret: Some(_), .. })
        ) {}
        self.run_until("the field's focus", |state| state["active"] == "INPUT");
    }

    pub fn type_mixed(&self, text: &str) {
        for c in text.chars() {
            match evdev_key(&c.to_string()) {
                Some(_) => self.press(&[], &c.to_string()),
                None => self.nest.type_char(c),
            }
        }
    }

    pub fn state(&self) -> serde_json::Value {
        self.webview
            .title()
            .and_then(|title| serde_json::from_str(&title).ok())
            .unwrap_or_default()
    }

    pub fn run_until(&mut self, what: &str, mut done: impl FnMut(&serde_json::Value) -> bool) {
        while !done(&self.state()) {
            self.turn(what);
        }
    }

    pub fn next_copy(&mut self) -> String {
        loop {
            if let Some(Event::Copied(text)) = self.turn("a copy") {
                return text;
            }
        }
    }

    pub fn until_shown(
        &mut self,
        what: &str,
        x: u32,
        y: u32,
        mut done: impl FnMut([u8; 3]) -> bool,
    ) {
        loop {
            let shown = drive(&mut self.gtk, self.session.shown(x, y));
            if done(shown) {
                return;
            }
            log::debug!("waiting for {what}: the session shows {shown:?}");
        }
    }

    fn turn(&mut self, what: &str) -> Option<Event> {
        let (titles, events) = (self.titles.clone(), self.events.clone());
        let woke = drive(&mut self.gtk, async {
            futures_lite::future::or(async { Some(events.recv().await) }, async {
                let _ = titles.recv().await;
                None
            })
            .await
        });
        match woke {
            None => None,
            Some(Ok(Event::Paste(paste))) => {
                paste.answer(self.clipboard.clone());
                None
            }
            Some(Ok(Event::Copied(text))) => {
                self.clipboard = Some(text.clone());
                Some(Event::Copied(text))
            }
            Some(Ok(event)) => Some(event),
            Some(Err(_)) => panic!("the nest stopped before {what}: {}", self.state()),
        }
    }

    pub fn press(&self, modifiers: &[u32], key: &str) {
        let (code, shift) = evdev_key(key).expect("a US key");
        let shift = shift.then_some(modifier::SHIFT);
        for &held in modifiers.iter().chain(shift.as_ref()) {
            self.nest.key(held, true);
        }
        self.nest.key(code, true);
        self.nest.key(code, false);
        for &held in modifiers.iter().chain(shift.as_ref()) {
            self.nest.key(held, false);
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        self.nest.leave_host();
    }
}

fn drive<T>(
    gtk: &mut Pin<Box<dyn Future<Output = Infallible>>>,
    future: impl Future<Output = T>,
) -> T {
    let mut future = std::pin::pin!(future);
    futures_lite::future::block_on(std::future::poll_fn(|cx| {
        let _ = gtk.as_mut().poll(cx);
        future.as_mut().poll(cx)
    }))
}

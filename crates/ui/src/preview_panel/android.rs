use super::events::{self, Event};
use crate::android_preview::{Browser, Event as JniEvent, Reply};
use crate::ui_prelude::*;
use futures::StreamExt as _;
use preview_mcp::page::ConsoleEntry;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

const CONSOLE: i32 = 8;
const AGENT: i32 = 9;

pub struct RawWebView {
    browser: Browser,
    frame: Cell<fuju::Rect>,
    appearance: Cell<(f32, bool)>,
    url: RefCell<String>,
    title: RefCell<String>,
}
impl RawWebView {
    pub(super) fn new(
        initial_url: &str,
        agent: &str,
        proxy: Option<&tcode_traverse::preview::ProxyEntry>,
        cx: &ClientUi,
    ) -> Result<(Self, futures::channel::mpsc::UnboundedReceiver<JniEvent>), String> {
        let (browser, events) = Browser::new(
            &serde_json::json!({
                "url": initial_url,
                "agent": agent,
                "proxy": proxy.map(|host| serde_json::json!({"origin": host.origin})),
            })
            .to_string(),
            cx,
        )?;
        Ok((
            Self {
                browser,
                frame: Cell::default(),
                appearance: Cell::default(),
                url: RefCell::new(initial_url.to_owned()),
                title: RefCell::new(String::new()),
            },
            events,
        ))
    }
    pub fn load_url(&self, url: &str) -> Result<(), String> {
        *self.url.borrow_mut() = url.to_owned();
        self.browser.command("navigate", url, [0; 4]);
        Ok(())
    }
    pub(super) fn run(&self, script: &str) {
        self.browser.command("run", script, [0; 4]);
    }
    pub fn reload(&self) -> Result<(), String> {
        self.browser.command("reload", "", [0; 4]);
        Ok(())
    }
    pub(super) fn stop(&self) {
        self.browser.command("stop", "", [0; 4]);
    }
    pub fn forward(&self) -> Result<(), String> {
        self.browser.command("forward", "", [0; 4]);
        Ok(())
    }
    pub(super) fn evaluate_json<T: 'static>(
        &self,
        script: &str,
        done: async_channel::Sender<Result<String, String>>,
        cx: &ModelCx<T>,
    ) {
        let request = self.browser.request("evaluate", script);
        cx.spawn(async move |_, _| {
            let result = futures::future::select(Box::pin(request), Box::pin(done.closed())).await;
            let result = match result {
                futures::future::Either::Left((Ok(Reply::Json(raw)), _)) => Ok(raw),
                futures::future::Either::Left((Err(error), _)) => Err(error),
                futures::future::Either::Left((Ok(Reply::Png(_)), _)) => {
                    Err("preview returned an image for JavaScript".into())
                }
                futures::future::Either::Right(_) => return,
            };
            let _ = done.try_send(result);
        })
        .detach();
    }
    pub(super) fn screenshot(
        &self,
        crop: &str,
    ) -> impl Future<Output = Result<Reply, String>> + use<> {
        self.browser.request("screenshot", crop)
    }
}

pub struct WebView {
    raw: Rc<RawWebView>,
    visible: bool,
}
impl WebView {
    pub(super) fn new(
        raw: RawWebView,
        mut events: futures::channel::mpsc::UnboundedReceiver<JniEvent>,
        page: super::page_agent::Events,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                if this
                    .update(cx, |view, cx| {
                        let forwarded = match event.kind {
                            CONSOLE => Some(Event::Console(ConsoleEntry {
                                level: event.title,
                                text: event.message,
                                location: (!event.url.is_empty())
                                    .then(|| format!("{}:{}", event.url, event.code)),
                            })),
                            AGENT => Some(Event::Message(event.message)),
                            _ => {
                                if !event.url.is_empty() {
                                    *view.raw.url.borrow_mut() = event.url.clone();
                                }
                                *view.raw.title.borrow_mut() = event.title;
                                events::android_event(
                                    event.kind,
                                    event.url,
                                    event.code,
                                    event.message,
                                )
                            }
                        };
                        if let Some(forwarded) = forwarded {
                            let _ = page.try_send(forwarded);
                        }
                        cx.changed();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            raw: Rc::new(raw),
            visible: false,
        }
    }
    pub fn raw(&self) -> &RawWebView {
        &self.raw
    }
    pub fn visible(&self) -> bool {
        self.visible
    }
    pub(super) fn bounds(&self) -> fuju::Rect {
        self.raw.frame.get()
    }
    pub(super) fn present(&self, opacity: f32, interactive: bool) {
        let next = (opacity, interactive);
        if self.raw.appearance.replace(next) != next {
            self.raw.browser.command(
                "present",
                "",
                [
                    (opacity * 255.).round() as i32,
                    i32::from(interactive),
                    0,
                    0,
                ],
            );
        }
    }
    pub(super) fn set_visible(&mut self, visible: bool) {
        if self.visible != visible {
            self.visible = visible;
            self.raw
                .browser
                .command(if visible { "show" } else { "hide" }, "", [0; 4]);
        }
    }
    pub fn back(&mut self) -> Result<(), String> {
        self.raw.browser.command("back", "", [0; 4]);
        Ok(())
    }
    pub(super) fn metadata(&self) -> (String, String) {
        (self.url(), self.raw.title.borrow().clone())
    }
    pub(super) fn url(&self) -> String {
        self.raw.url.borrow().clone()
    }
}
impl Drop for WebView {
    fn drop(&mut self) {
        self.set_visible(false);
    }
}
impl Component for WebView {
    fn view(&mut self, _window: &mut Surface, _cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let raw = self.raw.clone();
        block().fill().on_geometry(move |geometry, window, _| {
            let bounds = geometry.visible;
            raw.frame.set(bounds);
            let scale = window.scale_factor();
            let edge = |x: f32| (x * scale).round() as i32;
            let left = edge(bounds.x);
            let top = edge(bounds.y);
            let width = edge(bounds.right()) - left;
            let height = edge(bounds.bottom()) - top;
            raw.browser
                .command("bounds", "", [left, top, width, height]);
        })
    }
}

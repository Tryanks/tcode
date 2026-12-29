use crate::ui_prelude::*;
use std::collections::HashMap;
use std::rc::Weak;
use std::time::Duration;

#[cfg(target_os = "android")]
use super::android::WebView;
#[cfg(target_os = "windows")]
use super::webview2::WebView;
use gpui::{EntityId, WeakEntity};
#[cfg(not(any(target_os = "android", target_os = "windows")))]
use gpui_webview::WebView;
use preview_mcp::page::{self, Evaluated};
use serde_json::Value;
use tcode_protocol::PreviewResponse;

use super::capture;
use super::events::{
    Answer, Evaluating, Evaluation, Event, LoadError, LogicalUrl, Outcome, PageEvents, WaitFor,
};
use super::page_agent;
use super::unavailable_message;
use crate::store::WorkspaceStore;

#[cfg(any(target_os = "windows", target_os = "android"))]
pub(super) const STARTING_MESSAGE: &str = "preview is starting; retry the operation shortly";

const CLOSED: &str = "preview browser was closed";

#[derive(Clone)]
pub enum Availability {
    #[cfg(any(target_os = "windows", target_os = "android"))]
    Starting,
    Ready(Entity<WebView>),
    Unavailable,
}

enum WebViewSlot {
    #[cfg(any(target_os = "windows", target_os = "android"))]
    Creating {
        id: u64,
        pending_url: Option<String>,
    },
    Ready {
        view: Entity<WebView>,
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        remote: Option<super::remote::RemoteBrowser>,
        page: Box<Page>,
    },
}

struct Page {
    id: u64,
    events: PageEvents,
}

impl WebViewSlot {
    fn ready(&self) -> Option<&Entity<WebView>> {
        match self {
            #[cfg(any(target_os = "windows", target_os = "android"))]
            Self::Creating { .. } => None,
            Self::Ready { view, .. } => Some(view),
        }
    }

    fn is_ready(&self) -> bool {
        self.ready().is_some()
    }

    fn page(&self) -> Option<&Page> {
        match self {
            #[cfg(any(target_os = "windows", target_os = "android"))]
            Self::Creating { .. } => None,
            Self::Ready { page, .. } => Some(page),
        }
    }

    fn page_mut(&mut self) -> Option<&mut Page> {
        match self {
            #[cfg(any(target_os = "windows", target_os = "android"))]
            Self::Creating { .. } => None,
            Self::Ready { page, .. } => Some(page),
        }
    }

    fn availability(&self) -> Availability {
        match self {
            #[cfg(any(target_os = "windows", target_os = "android"))]
            Self::Creating { .. } => Availability::Starting,
            Self::Ready { view, .. } => Availability::Ready(view.clone()),
        }
    }
}

enum Creator {
    Available(platform::Adapter),
    Unavailable {
        adapter: Option<platform::Adapter>,
        error: String,
    },
}

pub struct BrowserLifecycle {
    owner: Weak<()>,
    store: WeakEntity<WorkspaceStore>,
    slots: HashMap<String, WebViewSlot>,
    next_page: u64,
    active_identity: HashMap<EntityId, (String, String)>,
    shown: HashMap<EntityId, String>,
    #[cfg(not(target_os = "android"))]
    panel_size: Option<gpui::Size<gpui::Pixels>>,
    creator: Creator,
    #[cfg(not(target_os = "windows"))]
    proxy: Option<tcode_traverse::preview::ProxyEntry>,
    endpoint: Option<tcode_traverse::preview::PreviewEndpoint>,
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "android"))]
    _native_proxy: Option<tcode_traverse::preview::NativeProxy>,
}

pub(super) struct KeyReconciliation {
    pub(super) key: Option<String>,
    pub(super) migrated_from: Option<String>,
}

impl BrowserLifecycle {
    pub(super) fn new(
        owner: Weak<()>,
        store: WeakEntity<WorkspaceStore>,
        proxy: Result<Option<crate::store::PreviewTarget>, String>,
    ) -> Self {
        let endpoint = proxy.as_ref().ok().and_then(|target| {
            target.as_ref().map(|(host, tunnels)| {
                tcode_traverse::preview::PreviewEndpoint::new(host, tunnels.clone())
            })
        });
        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "android"))]
        let mut native_proxy = None;
        let proxy: Result<Option<tcode_traverse::preview::ProxyEntry>, String> =
            proxy.and_then(|target| {
                target
                    .map(|_target| {
                        #[cfg(any(
                            target_os = "windows",
                            target_os = "linux",
                            target_os = "android"
                        ))]
                        {
                            let bridge = tcode_traverse::preview::NativeProxy::new(
                                endpoint.clone().unwrap(),
                            )?;
                            let entry = bridge.entry();
                            native_proxy = Some(bridge);
                            Ok(entry)
                        }
                        #[cfg(any(target_os = "macos", target_os = "ios"))]
                        Ok(tcode_traverse::preview::ProxyEntry {
                            origin: String::new(),
                        })
                    })
                    .transpose()
            });
        let creator = match proxy
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|proxy| platform::Adapter::new(proxy.as_ref()))
        {
            Ok(adapter) => Creator::Available(adapter),
            Err(error) => {
                log::warn!("preview: no webview ({error})");
                Creator::Unavailable {
                    adapter: None,
                    error,
                }
            }
        };
        Self {
            owner,
            #[cfg(not(target_os = "windows"))]
            proxy: proxy.ok().flatten(),
            endpoint,
            #[cfg(any(target_os = "windows", target_os = "linux", target_os = "android"))]
            _native_proxy: native_proxy,
            store,
            slots: HashMap::new(),
            next_page: 0,
            active_identity: HashMap::new(),
            shown: HashMap::new(),
            #[cfg(not(target_os = "android"))]
            panel_size: None,
            creator,
        }
    }

    pub(super) fn refresh_endpoint(&self, host: &tcode_client::pairing::PairedHost) {
        if let Some(endpoint) = &self.endpoint
            && let Err(error) = endpoint.update(host)
        {
            log::warn!("preview: could not refresh paired machine address: {error}");
        }
    }

    pub(super) fn active_identity(&self, owner: EntityId) -> Option<&(String, String)> {
        self.active_identity.get(&owner)
    }

    pub(super) fn is_shown(&self, key: &str) -> bool {
        self.shown.values().any(|shown| shown == key)
    }

    pub(super) fn forget_owner(&mut self, owner: EntityId, cx: &mut Context<Self>) {
        self.active_identity.remove(&owner);
        self.hide_except(owner, None, cx);
    }

    fn owner_is_live(&self) -> bool {
        self.owner.upgrade().is_some()
    }

    pub fn ensure(
        &mut self,
        key: &str,
        initial_url: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Availability {
        if let Some(slot) = self.slots.get(key) {
            return slot.availability();
        }
        if !self.owner_is_live() || matches!(self.creator, Creator::Unavailable { .. }) {
            return Availability::Unavailable;
        }
        platform::start(self, key, initial_url, window, cx)
    }

    pub fn navigate(
        &mut self,
        key: &str,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Availability {
        let availability = self.ensure(key, Some(url), window, cx);
        match &availability {
            Availability::Ready(webview) => {
                let webview = webview.clone();
                self.load(key, &webview, url, cx);
            }
            #[cfg(any(target_os = "windows", target_os = "android"))]
            Availability::Starting => {
                if let Some(WebViewSlot::Creating { pending_url, .. }) = self.slots.get_mut(key) {
                    *pending_url = Some(url.to_string());
                }
            }
            Availability::Unavailable => {}
        }
        availability
    }

    fn load(&mut self, key: &str, webview: &Entity<WebView>, url: &str, cx: &mut Context<Self>) {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let mapped = self
            .remote_browser(key)
            .map(|remote| remote.navigate(url))
            .transpose();
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let actual = mapped
            .as_ref()
            .ok()
            .and_then(Option::as_deref)
            .unwrap_or(url);
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        let actual = url;
        if let Some(page) = self.slots.get_mut(key).and_then(WebViewSlot::page_mut) {
            let now = cx.background_executor().now();
            let outcome = page.events.navigate_to(actual, now);
            self.apply(key, outcome, cx);
        }
        let raw = webview.read(cx).raw();
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let mapped = match mapped {
            Ok(mapped) => mapped,
            Err(message) => {
                self.fail_load(key, url, "RemotePreview", message, cx);
                return;
            }
        };
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let url = mapped.as_deref().unwrap_or(url);
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if objc2_foundation::NSURL::URLWithString(&objc2_foundation::NSString::from_str(url))
            .is_none()
        {
            let message = "this is not a URL the browser can load".to_owned();
            self.fail_load(key, url, "InvalidURL", message, cx);
            return;
        }
        if let Err(error) = raw.load_url(url) {
            self.fail_load(key, url, "load_url", error.to_string(), cx);
        }
    }

    fn fail_load(
        &mut self,
        key: &str,
        url: &str,
        code: &str,
        message: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(page) = self.slots.get_mut(key).and_then(WebViewSlot::page_mut) {
            let outcome = page.events.handle(
                Event::Failed(LoadError {
                    url: url.to_owned(),
                    code: code.to_owned(),
                    message,
                }),
                cx.background_executor().now(),
            );
            self.apply(key, outcome, cx);
        }
    }

    /// Show `key`'s page for the panel `owner`, whose element has laid it out
    /// for this frame, letting go of what that panel showed. Pages other
    /// panels show are theirs to place.
    ///
    /// On macOS and iOS a page fades in and out (`PreviewPanel::native_fade`).
    /// Gap: on Windows, Linux and Android it shows and hides at once.
    /// gpui-fast-windows' native surface has no opacity (its
    /// `DCompositionCreateDevice` visual is not an `IDCompositionVisual3`),
    /// gpui-webview has none, and an X11 child window or an Android view is
    /// not faded here; a snapshot drawn by GPUI in the page's place is the
    /// open alternative.
    pub(super) fn show_for(&mut self, owner: EntityId, key: Option<&str>, cx: &mut Context<Self>) {
        #[cfg_attr(not(any(target_os = "macos", target_os = "ios")), allow(unused_mut))]
        let mut fading = self.set_wanted(owner, key);
        for (candidate, slot) in &self.slots {
            let Some(view) = slot.ready() else {
                continue;
            };
            let visible = Some(candidate.as_str()) == key;
            if visible {
                view.update(cx, |view, _| {
                    #[cfg(any(target_os = "macos", target_os = "ios"))]
                    if !view.visible() {
                        fade::set_alpha(view.raw(), 0.);
                        fading = true;
                    }
                    set_webview_visible(view, true);
                });
            } else if !self.shown.values().any(|shown| shown == candidate) {
                leave(view, cx);
            }
            #[cfg(not(target_os = "android"))]
            if visible {
                let size = view.read(cx).bounds().size;
                if size.width > gpui::px(0.) && size.height > gpui::px(0.) {
                    self.panel_size = Some(size);
                }
            }
        }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if fading {
            cx.notify();
        }
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        let _ = fading;
    }

    fn set_wanted(&mut self, owner: EntityId, key: Option<&str>) -> bool {
        if self.shown.get(&owner).map(String::as_str) == key {
            return false;
        }
        match key {
            Some(key) => self.shown.insert(owner, key.to_owned()),
            None => self.shown.remove(&owner),
        };
        true
    }

    #[cfg(not(target_os = "android"))]
    pub fn stage_hidden(
        &self,
        key: &str,
        canvas: Option<gpui::Size<gpui::Pixels>>,
        fallback: gpui::Size<gpui::Pixels>,
        cx: &App,
    ) {
        let Some(view) = self.ready_view(key) else {
            return;
        };
        let view = view.read(cx);
        if view.visible() {
            return;
        }
        let own = Some(view.bounds().size)
            .filter(|size| size.width > gpui::px(0.) && size.height > gpui::px(0.));
        let size = canvas.or(self.panel_size).or(own).unwrap_or(fallback);
        #[cfg(target_os = "windows")]
        view.stage(size);
        #[cfg(not(target_os = "windows"))]
        let rect = wry::Rect {
            position: wry::dpi::LogicalPosition::new(-20000., -20000.).into(),
            size: wry::dpi::LogicalSize::new(f64::from(size.width), f64::from(size.height)).into(),
        };
        #[cfg(not(target_os = "windows"))]
        if let Err(error) = view.set_bounds(rect) {
            log::debug!("preview: failed to size hidden webview {key}: {error}");
        }
        #[cfg(target_os = "ios")]
        super::ios::set_frame(
            view.raw(),
            gpui::Bounds::new(gpui::point(gpui::px(-20000.), gpui::px(-20000.)), size),
        );
    }

    pub(super) fn hide_except(
        &mut self,
        owner: EntityId,
        key: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.shown.get(&owner).map(String::as_str) != key && self.set_wanted(owner, None) {
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            cx.notify();
        }
        for (candidate, slot) in &self.slots {
            if Some(candidate.as_str()) == key || self.is_shown(candidate) {
                continue;
            }
            let Some(view) = slot.ready() else {
                continue;
            };
            leave(view, cx);
        }
    }

    pub fn hide_now(&mut self, key: Option<&str>, cx: &mut Context<Self>) {
        self.shown
            .retain(|_, shown| key.is_some_and(|key| key != shown));
        for (_, slot) in self
            .slots
            .iter()
            .filter(|(candidate, _)| key.is_none_or(|key| key == candidate.as_str()))
        {
            if let Some(view) = slot.ready() {
                view.update(cx, |view, _| set_webview_visible(view, false));
            }
        }
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(super) fn has_pages(&self) -> bool {
        !self.slots.is_empty()
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(super) fn native_pages(
        &self,
    ) -> Vec<crate::motion::native_fade::NativeEntry<Entity<WebView>>> {
        self.slots
            .iter()
            .filter_map(|(key, slot)| {
                let view = slot.ready()?;
                Some((
                    view.entity_id().to_string().into(),
                    view.clone(),
                    self.is_shown(key),
                ))
            })
            .collect()
    }

    pub(super) fn reconcile_key(
        &mut self,
        owner: EntityId,
        current: Option<(String, String)>,
    ) -> KeyReconciliation {
        let migration = match (self.active_identity.get(&owner), current.as_ref()) {
            (Some((old_session, old_key)), Some((session, key)))
                if old_session == session && old_key != key =>
            {
                Some((old_key.clone(), key.clone()))
            }
            _ => None,
        };
        let migrated_from = migration.map(|(old_key, key)| {
            self.migrate_key(&old_key, &key);
            old_key
        });
        match &current {
            Some(current) => self.active_identity.insert(owner, current.clone()),
            None => self.active_identity.remove(&owner),
        };
        KeyReconciliation {
            key: current.map(|(_, key)| key),
            migrated_from,
        }
    }

    fn migrate_key(&mut self, old_key: &str, key: &str) {
        if let Some(slot) = self.slots.remove(old_key) {
            if self.slots.contains_key(key) {
                drop(slot);
            } else {
                self.slots.insert(key.to_string(), slot);
            }
        }
    }

    pub fn drop_view(&mut self, key: &str, cx: &App) {
        self.close_page(key, cx);
        self.slots.remove(key);
    }

    pub fn prune(&mut self, live: impl Fn(&str, &App) -> bool, cx: &App) {
        let deleted = self
            .slots
            .keys()
            .filter(|key| !live(key, cx))
            .cloned()
            .collect::<Vec<_>>();
        for key in deleted {
            self.close_page(&key, cx);
            self.slots.remove(&key);
        }
    }

    pub(super) fn load_error(&self, key: &str, cx: &App) -> Option<LoadError> {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if let Some(remote) = self.remote_browser(key) {
            let routes = remote.routes.borrow();
            if let Some(message) = routes.error() {
                return Some(LoadError {
                    url: routes.current_url().unwrap_or_default().into(),
                    code: "RemotePreview".into(),
                    message,
                });
            }
        }
        let _ = cx;
        let mut error = self.slots.get(key)?.page()?.events.load_error()?.clone();
        error.url = self.logical_url(key, &error.url);
        Some(error)
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn remote_browser(&self, key: &str) -> Option<&super::remote::RemoteBrowser> {
        match self.slots.get(key)? {
            WebViewSlot::Ready { remote, .. } => remote.as_ref(),
        }
    }

    pub(super) fn logical_url(&self, _key: &str, actual: &str) -> String {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if let Some(remote) = self.remote_browser(_key) {
            return remote.routes.borrow().logical_url(actual);
        }
        actual.into()
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(super) fn remote_url(&self, key: &str) -> Option<String> {
        self.remote_browser(key)?
            .routes
            .borrow()
            .current_url()
            .map(str::to_owned)
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(super) fn external_url(&self, key: &str, logical: &str) -> Option<String> {
        match self.remote_browser(key) {
            Some(remote) => remote.routes.borrow().external_url(logical),
            None if self.proxy.is_some() => None,
            None => Some(logical.into()),
        }
    }

    fn close_page(&mut self, key: &str, cx: &App) {
        if let Some(view) = self.ready_view(key) {
            page_agent::forget(view.read(cx).raw());
        }
        if let Some(page) = self.slots.get_mut(key).and_then(WebViewSlot::page_mut) {
            page.events.close();
        }
    }

    pub fn unavailable_error(&self) -> Option<&str> {
        match &self.creator {
            Creator::Available(_) => None,
            Creator::Unavailable { error, .. } => Some(error),
        }
    }

    pub(super) fn ready_view(&self, key: &str) -> Option<Entity<WebView>> {
        self.slots.get(key).and_then(WebViewSlot::ready).cloned()
    }

    fn open_page(
        &mut self,
        nonce: String,
        loading: bool,
    ) -> (
        Box<Page>,
        page_agent::Events,
        async_channel::Receiver<Event>,
    ) {
        self.next_page += 1;
        let (events, receiver) = async_channel::unbounded();
        (
            Box::new(Page {
                id: self.next_page,
                events: PageEvents::new(nonce, loading),
            }),
            events,
            receiver,
        )
    }

    fn watch_page(&self, id: u64, events: async_channel::Receiver<Event>, cx: &mut Context<Self>) {
        use crate::ContextSpawnExt as _;
        cx.spawn_recv(events, move |lifecycle, event, cx| {
            lifecycle.page_event(id, event, cx);
        })
        .detach();
    }

    fn page_event(&mut self, id: u64, event: Event, cx: &mut Context<Self>) {
        log::trace!("preview: page {id} {event:.300?}");
        let Some(key) = self
            .slots
            .iter()
            .find_map(|(key, slot)| (slot.page()?.id == id).then(|| key.clone()))
        else {
            return;
        };
        if let Event::NewWindow(url) = &event {
            if let Some(view) = self.ready_view(&key) {
                self.load(&key, &view, url, cx);
            }
            return;
        }
        let Some(page) = self.slots.get_mut(&key).and_then(WebViewSlot::page_mut) else {
            return;
        };
        let outcome = page.events.handle(event, cx.background_executor().now());
        self.apply(&key, outcome, cx);
    }

    fn apply(&mut self, key: &str, outcome: Outcome, cx: &mut Context<Self>) {
        if let Some(view) = self.ready_view(key) {
            for script in &outcome.scripts {
                page_agent::run(view.read(cx).raw(), script);
            }
            for evaluating in outcome.evaluations {
                self.run_evaluation(key, &view, evaluating, cx);
            }
        }
        for (call, after) in outcome.timers {
            self.expire_after(key, call, after, cx);
        }
        if outcome.user_acted {
            log::debug!("preview: the user acted on {key}'s page");
            let _ = self
                .store
                .update(cx, |store, _| store.report_page_input(key));
        }
        if outcome.changed {
            cx.notify();
        }
    }

    fn run_evaluation(
        &self,
        key: &str,
        view: &Entity<WebView>,
        evaluating: Evaluating,
        cx: &mut Context<Self>,
    ) {
        let Evaluating {
            evaluation: Evaluation { js, timeout, reply },
            doc,
        } = evaluating;
        let settled = format!("tcode-{}", page_agent::nonce());
        let (done, evaluated) = async_channel::bounded(1);
        evaluate_in_page(view, &page::evaluate(&js, &settled), done, cx);
        let key = key.to_owned();
        cx.spawn(async move |this, cx| {
            let answer = async {
                let raw = evaluated.recv().await.map_err(|_| CLOSED.to_owned())??;
                match page::parse_evaluated(&raw)? {
                    Evaluated::Value(value) => Ok(value),
                    Evaluated::Pending => this
                        .update(cx, |lifecycle, cx| {
                            lifecycle.ask(&key, cx, |events, answer, now| {
                                events.promise(&settled, doc.as_deref(), timeout, answer, now)
                            })
                        })
                        .map_err(|_| CLOSED.to_owned())?
                        .recv()
                        .await
                        .map_err(|_| CLOSED.to_owned())?,
                }
            };
            let answer = futures_lite::future::or(async { Some(answer.await) }, async {
                reply.closed().await;
                None
            });
            if let Some(answer) = answer.await {
                let _ = reply.try_send(answer.map(PreviewResponse::Json));
            }
        })
        .detach();
    }

    fn expire_after(&self, key: &str, call: u64, after: Duration, cx: &mut Context<Self>) {
        let Some(page) = self.page_id(key) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |lifecycle, cx| {
                let now = cx.background_executor().now();
                let Some((key, outcome)) = lifecycle.slots.iter_mut().find_map(|(key, slot)| {
                    let page = slot.page_mut().filter(|candidate| candidate.id == page)?;
                    Some((key.clone(), page.events.expire(call, now)))
                }) else {
                    return;
                };
                lifecycle.apply(&key, outcome, cx);
            });
        })
        .detach();
    }

    fn page_id(&self, key: &str) -> Option<u64> {
        Some(self.slots.get(key)?.page()?.id)
    }

    fn forget_when_abandoned(&self, key: &str, call: u64, answer: Answer, cx: &mut Context<Self>) {
        let Some(page) = self.page_id(key) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            answer.closed().await;
            let _ = this.update(cx, |lifecycle, _| {
                if let Some(page) = lifecycle
                    .slots
                    .values_mut()
                    .filter_map(WebViewSlot::page_mut)
                    .find(|candidate| candidate.id == page)
                {
                    page.events.forget(call);
                }
            });
        })
        .detach();
    }

    fn ask(
        &mut self,
        key: &str,
        cx: &mut Context<Self>,
        ask: impl FnOnce(&mut PageEvents, Answer, std::time::Instant) -> (u64, Outcome),
    ) -> async_channel::Receiver<Result<Value, String>> {
        let (answer, answered): (Answer, _) = async_channel::bounded(1);
        let Some(page) = self.slots.get_mut(key).and_then(WebViewSlot::page_mut) else {
            let _ = answer.try_send(Err("preview browser is not open".into()));
            return answered;
        };
        let now = cx.background_executor().now();
        let (id, outcome) = ask(&mut page.events, answer.clone(), now);
        self.apply(key, outcome, cx);
        self.forget_when_abandoned(key, id, answer, cx);
        answered
    }

    pub fn call(
        &mut self,
        key: &str,
        method: &'static str,
        args: Value,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<Value, String>> {
        self.ask(key, cx, |events, answer, now| {
            events.call(method, args, answer, now)
        })
    }

    pub fn act(
        &mut self,
        key: &str,
        method: &'static str,
        args: Value,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<Value, String>> {
        self.ask(key, cx, |events, answer, now| {
            events.act(method, args, answer, now)
        })
    }

    pub fn arrive(
        &mut self,
        key: &str,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<Value, String>> {
        self.ask(key, cx, |events, answer, now| events.arrive(answer, now))
    }

    pub fn wait(
        &mut self,
        key: &str,
        selector: Option<String>,
        text: Option<String>,
        url_includes: Option<String>,
        timeout: Duration,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<Value, String>> {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let logical: LogicalUrl = match self.remote_browser(key) {
            Some(remote) => {
                let routes = remote.routes.clone();
                Box::new(move |actual| routes.borrow().logical_url(actual))
            }
            None => Box::new(str::to_owned),
        };
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        let logical: LogicalUrl = Box::new(str::to_owned);
        self.ask(key, cx, |events, answer, now| {
            events.wait(
                WaitFor {
                    selector,
                    text,
                    url_includes,
                    logical,
                    deadline: now + timeout,
                },
                answer,
                now,
            )
        })
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub(super) fn loading(&mut self, view: &Entity<WebView>, cx: &mut Context<Self>) {
        let Some((key, page)) = self.slots.iter_mut().find_map(|(key, slot)| match slot {
            WebViewSlot::Ready {
                view: candidate,
                page,
                ..
            } if candidate == view => Some((key.clone(), page)),
            _ => None,
        }) else {
            return;
        };
        let outcome = page.events.navigate(cx.background_executor().now());
        self.apply(&key, outcome, cx);
    }

    pub(super) fn stop(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(WebViewSlot::Ready { view, page, .. }) = self.slots.get_mut(key) else {
            return;
        };
        page_agent::stop(view.read(cx).raw());
        let outcome = page.events.stopped(cx.background_executor().now());
        self.apply(key, outcome, cx);
    }

    pub(super) fn page_settled(&self, key: &str) -> bool {
        self.slots
            .get(key)
            .and_then(WebViewSlot::page)
            .is_some_and(|page| page.events.settled())
    }

    pub fn screenshot(
        &mut self,
        key: &str,
        reference: Option<String>,
        full_page: bool,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<PreviewResponse, String>> {
        let (reply, pictured) = async_channel::bounded(1);
        #[cfg(target_os = "android")]
        if !self.is_shown(key) {
            let _ = reply.try_send(Err(
                "preview is not visible; open the Preview panel before taking a screenshot".into(),
            ));
            return pictured;
        }
        let Some(view) = self.ready_view(key) else {
            let _ = reply.try_send(Err("preview browser is not open".into()));
            return pictured;
        };
        let Some(reference) = reference else {
            let region = if full_page {
                capture::Region::FullPage
            } else {
                capture::Region::Viewport
            };
            capture::capture(&view, region, reply, cx);
            return pictured;
        };
        let measured = self.call(key, "rect", serde_json::json!({ "ref": reference }), cx);
        cx.spawn(async move |_, cx| {
            let measured = futures_lite::future::or(async { Some(measured.recv().await) }, async {
                reply.closed().await;
                None
            });
            let Some(measured) = measured.await else {
                return;
            };
            let element = match measured {
                Ok(Ok(value)) => capture::ElementBox::from_agent(&value)
                    .ok_or_else(|| "the page agent measured no box".to_string()),
                Ok(Err(error)) => Err(error),
                Err(_) => Err("preview browser was closed".into()),
            };
            match element {
                Ok(element) => {
                    cx.update(|cx| {
                        capture::capture(&view, capture::Region::Element(element), reply, cx)
                    });
                }
                Err(error) => {
                    let _ = reply.send(Err(error)).await;
                }
            }
        })
        .detach();
        pictured
    }

    pub(super) fn page_loading(&self, key: &str) -> bool {
        self.slots
            .get(key)
            .and_then(WebViewSlot::page)
            .is_some_and(|page| page.events.navigating())
    }

    pub fn console(&self, key: &str) -> Option<Value> {
        self.slots.get(key)?.page()?.events.console()
    }

    pub(super) fn reload(&self, key: &str, cx: &App) {
        if let Some(view) = self.ready_view(key)
            && let Err(error) = view.read(cx).raw().reload()
        {
            log::debug!("preview: failed to reload: {error}");
        }
    }

    pub(super) fn evaluate_json(
        &mut self,
        key: &str,
        initial_url: Option<&str>,
        evaluation: Evaluation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.ensure(key, initial_url, window, cx) {
            Availability::Ready(_) => {}
            #[cfg(any(target_os = "windows", target_os = "android"))]
            Availability::Starting => {
                let _ = evaluation.reply.try_send(Err(STARTING_MESSAGE.into()));
                return;
            }
            Availability::Unavailable => {
                let error = self.unavailable_error().unwrap_or_default();
                let _ = evaluation.reply.try_send(Err(unavailable_message(error)));
                return;
            }
        }
        let Some(page) = self.slots.get_mut(key).and_then(WebViewSlot::page_mut) else {
            let _ = evaluation
                .reply
                .try_send(Err("preview browser is not open".into()));
            return;
        };
        let outcome = page.events.evaluate(evaluation);
        self.apply(key, outcome, cx);
    }

    fn record_unavailable(&mut self, error: String, cx: &mut Context<Self>) {
        log::warn!("preview: no webview ({error})");
        let previous = std::mem::replace(
            &mut self.creator,
            Creator::Unavailable {
                adapter: None,
                error: error.clone(),
            },
        );
        let adapter = match previous {
            Creator::Available(adapter) => Some(adapter),
            Creator::Unavailable { adapter, .. } => adapter,
        };
        self.creator = Creator::Unavailable { adapter, error };
        self.slots.retain(|_, slot| slot.is_ready());
        cx.notify();
    }

    #[cfg(any(target_os = "windows", target_os = "android"))]
    fn has_creation(&self, creation_id: u64) -> bool {
        self.slots.values().any(|slot| {
            matches!(
                slot,
                WebViewSlot::Creating { id, .. } if *id == creation_id
            )
        })
    }

    #[cfg(any(target_os = "windows", target_os = "android"))]
    fn remove_creation(&mut self, creation_id: u64) -> Option<(String, Option<String>)> {
        let key = self.slots.iter().find_map(|(key, slot)| {
            matches!(
                slot,
                WebViewSlot::Creating { id, .. } if *id == creation_id
            )
            .then(|| key.clone())
        })?;
        let WebViewSlot::Creating { pending_url, .. } = self.slots.remove(&key)? else {
            unreachable!("creation key stopped referring to a creating slot");
        };
        Some((key, pending_url))
    }

    #[cfg(target_os = "windows")]
    fn install_created_webview(
        &mut self,
        key: String,
        pending_url: Option<String>,
        controller: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2CompositionController,
        nonce: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prepared = match WebView::prepare(controller.clone(), window) {
            Ok(prepared) => prepared,
            Err(error) => {
                super::webview2::discard(&controller);
                self.record_unavailable(error, cx);
                return;
            }
        };
        let raw = prepared.raw();
        let (page, events, receiver) = self.open_page(nonce.clone(), pending_url.is_some());
        page_agent::install(raw, events, &nonce);
        if let Some(url) = &pending_url
            && let Err(error) = raw.load_url(url)
        {
            log::warn!("preview: failed to replay URL for {key}: {error}");
        }
        let id = page.id;
        let webview = cx.new(|cx| WebView::new(prepared, window, cx));
        self.slots.insert(
            key,
            WebViewSlot::Ready {
                view: webview,
                page,
            },
        );
        self.watch_page(id, receiver, cx);
        cx.notify();
    }
}

fn evaluate_in_page(
    view: &Entity<WebView>,
    script: &str,
    done: async_channel::Sender<Result<String, String>>,
    cx: &Context<BrowserLifecycle>,
) {
    #[cfg(target_os = "android")]
    view.read(cx).raw().evaluate_json(script, done, cx);
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    page_agent::evaluate(view.read(cx).raw(), script, move |result| {
        let _ = done.try_send(result);
    });
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let result = view.read(cx).raw().evaluate_script_with_callback(
            script,
            clone_move!(done => move |raw: String| {
                let _ = done.try_send(Ok(raw));
            }),
        );
        if result.is_err() {
            let _ = done.try_send(Err("failed to evaluate script in preview".into()));
        }
    }
}

fn leave(view: &Entity<WebView>, cx: &mut App) {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    let _ = (view, cx);
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    view.update(cx, |view, _| {
        if view.visible() {
            set_webview_visible(view, false);
        }
    });
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod fade {
    use gpui::{App, Bounds, Entity, Pixels};
    use gpui_webview::WebView;

    use crate::motion::native_fade::NativeView;

    pub(super) fn set_alpha(raw: &wry::WebView, alpha: f32) {
        #[cfg(target_os = "macos")]
        {
            use wry::WebViewExtMacOS as _;
            raw.webview().setAlphaValue(f64::from(alpha));
        }
        #[cfg(target_os = "ios")]
        {
            use wry::WebViewExtIOS as _;
            raw.webview().setAlpha(f64::from(alpha));
        }
    }

    impl NativeView for Entity<WebView> {
        fn shown(&self, cx: &App) -> bool {
            self.read(cx).visible()
        }

        fn hide(&self, cx: &mut App) {
            self.update(cx, |view, _| super::set_webview_visible(view, false));
        }

        fn set_alpha(&self, alpha: f32, cx: &App) {
            set_alpha(self.read(cx).raw(), alpha);
        }

        #[cfg(target_os = "ios")]
        fn set_inert(&self, inert: bool, cx: &App) {
            use wry::WebViewExtIOS as _;
            self.read(cx)
                .raw()
                .webview()
                .setUserInteractionEnabled(!inert);
        }

        fn bounds(&self, cx: &App) -> Bounds<Pixels> {
            self.read(cx).bounds()
        }
    }
}

#[cfg(not(target_os = "android"))]
fn set_webview_visible(view: &mut WebView, visible: bool) {
    if let Err(error) = view.set_visible(visible) {
        log::debug!("preview: failed to set webview visibility to {visible}: {error}");
    }
}

#[cfg(target_os = "android")]
fn set_webview_visible(view: &mut WebView, visible: bool) {
    if visible {
        view.show();
    } else {
        view.hide();
        if let Err(error) = view.raw().focus_parent() {
            log::debug!("preview: failed to focus parent while hiding webview: {error}");
        }
        if let Err(error) = view.raw().set_visible(false) {
            log::debug!("preview: failed to hide native webview: {error}");
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "android")))]
mod platform {
    use super::*;

    pub(super) struct Adapter;

    impl Adapter {
        pub(super) fn new(
            _proxy: Option<&tcode_traverse::preview::ProxyEntry>,
        ) -> Result<Self, String> {
            Ok(Self)
        }
    }

    pub(super) fn start(
        lifecycle: &mut BrowserLifecycle,
        key: &str,
        _initial_url: Option<&str>,
        window: &mut Window,
        cx: &mut Context<BrowserLifecycle>,
    ) -> Availability {
        #[cfg(target_os = "linux")]
        if let Err(error) = gtk_dlopen::load() {
            lifecycle.record_unavailable(format!("WebKitGTK 4.1 could not be loaded: {error}"), cx);
            return Availability::Unavailable;
        }
        let nonce = page_agent::nonce();
        let (page, events, receiver) = lifecycle.open_page(nonce.clone(), false);
        let builder = page_agent::observe(wry::WebViewBuilder::new().with_devtools(true), &events);
        let builder = match super::super::proxy::builder(builder, lifecycle.proxy.as_ref()) {
            Ok(builder) => builder,
            Err(error) => {
                lifecycle.record_unavailable(error, cx);
                return Availability::Unavailable;
            }
        };
        #[cfg(target_os = "linux")]
        let wayland = super::super::wayland::active(window);
        #[cfg(target_os = "linux")]
        let built = if wayland {
            super::super::wayland::build(builder, window, cx)
        } else {
            WebView::build(builder, window, cx)
        };
        #[cfg(not(target_os = "linux"))]
        let built = WebView::build(builder, window, cx);
        let webview = match built {
            Ok(webview) => cx.new(|_| webview),
            Err(error) => {
                lifecycle.record_unavailable(error.to_string(), cx);
                return Availability::Unavailable;
            }
        };
        keep_pages_out_of_fullscreen(webview.read(cx).raw());
        page_agent::install(webview.read(cx).raw(), events, &nonce);
        lifecycle.watch_page(page.id, receiver, cx);
        #[cfg(target_os = "linux")]
        if !wayland {
            trap_gdk_x_errors();
        }
        #[cfg(target_os = "ios")]
        super::super::ios::adopt(webview.read(cx).raw());
        #[cfg(target_os = "macos")]
        keep_scripts_off_the_keyboard(webview.read(cx).raw());
        webview.update(cx, |view, _| set_webview_visible(view, false));
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let remote = lifecycle
            .endpoint
            .clone()
            .map(|endpoint| super::super::remote::RemoteBrowser::install(&webview, endpoint, cx));
        lifecycle.slots.insert(
            key.to_string(),
            WebViewSlot::Ready {
                view: webview.clone(),
                #[cfg(any(target_os = "macos", target_os = "ios"))]
                remote,
                page,
            },
        );
        Availability::Ready(webview)
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn keep_pages_out_of_fullscreen(raw: &wry::WebView) {
        #[cfg(target_os = "ios")]
        use wry::WebViewExtIOS as _;
        #[cfg(target_os = "macos")]
        use wry::WebViewExtMacOS as _;

        unsafe {
            raw.webview()
                .configuration()
                .preferences()
                .setElementFullscreenEnabled(false);
        }
    }

    #[cfg(target_os = "linux")]
    fn keep_pages_out_of_fullscreen(raw: &wry::WebView) {
        use webkit2gtk::{SettingsExt as _, WebViewExt as _};
        use wry::WebViewExtUnix as _;

        if let Some(settings) = raw.webview().settings() {
            settings.set_enable_fullscreen(false);
        }
    }

    /// A page takes the keyboard when the user presses it, never because its
    /// script focused an element. WebKit otherwise makes the web view the
    /// window's first responder for that, hidden or not, and GPUI's fields
    /// then get no text while GPUI still shows them focused.
    ///
    /// Gap: GPUI Fast refuses such a request only from its own `NativeView`s,
    /// and gpui-webview puts the page on a composition surface instead.
    #[cfg(target_os = "macos")]
    fn keep_scripts_off_the_keyboard(raw: &wry::WebView) {
        use objc2::runtime::NSObjectProtocol as _;
        use wry::WebViewExtMacOS as _;

        let webview = raw.webview();
        if !webview.respondsToSelector(objc2::sel!(_setShouldSuppressFirstResponderChanges:)) {
            log::warn!("preview: a page's script can take the keyboard on this macOS");
            return;
        }
        let () =
            unsafe { objc2::msg_send![&*webview, _setShouldSuppressFirstResponderChanges: true] };
    }
}

#[cfg(target_os = "linux")]
fn trap_gdk_x_errors() {
    static TRAPPED: std::sync::Once = std::sync::Once::new();
    TRAPPED.call_once(gdk::error_trap_push);
}

#[cfg(target_os = "windows")]
mod platform {
    use std::rc::Rc;

    use super::super::webview2;
    use super::*;

    pub(super) struct Adapter {
        environment: Rc<webview2::Environment>,
        private: bool,
        next_creation_id: u64,
    }

    impl Adapter {
        pub(super) fn new(
            proxy: Option<&tcode_traverse::preview::ProxyEntry>,
        ) -> Result<Self, String> {
            Ok(Self {
                environment: Rc::new(webview2::Environment::new(proxy)?),
                private: proxy.is_some(),
                next_creation_id: 0,
            })
        }
    }

    pub(super) fn start(
        lifecycle: &mut BrowserLifecycle,
        key: &str,
        initial_url: Option<&str>,
        window: &mut Window,
        cx: &mut Context<BrowserLifecycle>,
    ) -> Availability {
        let (environment, private, creation_id) = match &mut lifecycle.creator {
            Creator::Available(adapter) => {
                adapter.next_creation_id = adapter.next_creation_id.wrapping_add(1).max(1);
                (
                    adapter.environment.clone(),
                    adapter.private,
                    adapter.next_creation_id,
                )
            }
            Creator::Unavailable { .. } => return Availability::Unavailable,
        };
        let parent = match webview2::parent_window(window) {
            Ok(parent) => parent,
            Err(error) => {
                lifecycle.record_unavailable(error, cx);
                return Availability::Unavailable;
            }
        };

        let creation_key = key.to_string();
        lifecycle.slots.insert(
            creation_key.clone(),
            WebViewSlot::Creating {
                id: creation_id,
                pending_url: initial_url.map(str::to_string),
            },
        );
        let nonce = page_agent::nonce();

        cx.spawn_in(window, async move |lifecycle, cx| {
            let slot_is_live = lifecycle
                .read_with(cx, |lifecycle, _| {
                    lifecycle.owner_is_live() && lifecycle.has_creation(creation_id)
                })
                .unwrap_or(false);
            if !slot_is_live {
                return;
            }
            if cx.update(|_, _| ()).is_err() {
                let _ = lifecycle.update(cx, |lifecycle, cx| {
                    lifecycle.remove_creation(creation_id);
                    cx.notify();
                });
                return;
            }

            let built = match webview2::create(environment, parent, private).await {
                Ok(controller) => {
                    let prepared = match webview2::core_webview(&controller) {
                        Ok(webview) => page_agent::prepare(webview, nonce.clone()).await,
                        Err(error) => Err(error.to_string()),
                    };
                    match prepared {
                        Ok(()) => Ok(controller),
                        Err(error) => {
                            webview2::discard(&controller);
                            Err(format!("the page agent could not be installed: {error}"))
                        }
                    }
                }
                Err(error) => Err(error),
            };

            match built {
                Ok(controller) => {
                    let mut controller = Some(controller);
                    let installed = matches!(
                        cx.update(|window, app| {
                            lifecycle.update(app, |lifecycle, cx| {
                                if !lifecycle.owner_is_live() {
                                    return false;
                                }
                                let Some((key, pending_url)) =
                                    lifecycle.remove_creation(creation_id)
                                else {
                                    return false;
                                };
                                lifecycle.install_created_webview(
                                    key,
                                    pending_url,
                                    controller.take().expect("controller already consumed"),
                                    nonce.clone(),
                                    window,
                                    cx,
                                );
                                true
                            })
                        }),
                        Ok(Ok(true))
                    );
                    if let Some(controller) = controller {
                        webview2::discard(&controller);
                    }
                    if !installed {
                        log::debug!(
                            "preview: discarded stale creation {creation_id} for {creation_key}"
                        );
                    }
                }
                Err(error) => {
                    let recorded = matches!(
                        cx.update(|_, app| {
                            lifecycle.update(app, |lifecycle, cx| {
                                if !lifecycle.owner_is_live()
                                    || !lifecycle.has_creation(creation_id)
                                {
                                    return false;
                                }
                                lifecycle.record_unavailable(error.clone(), cx);
                                true
                            })
                        }),
                        Ok(Ok(true))
                    );
                    if !recorded {
                        log::debug!(
                            "preview: creation {creation_id} for {creation_key} failed after teardown: {error}"
                        );
                    }
                }
            }
        })
        .detach();

        Availability::Starting
    }
}

#[cfg(target_os = "android")]
mod platform {
    use super::*;
    use futures::StreamExt as _;
    pub(super) struct Adapter {
        next_creation_id: u64,
    }
    impl Adapter {
        pub(super) fn new(
            _proxy: Option<&tcode_traverse::preview::ProxyEntry>,
        ) -> Result<Self, String> {
            Ok(Self {
                next_creation_id: 0,
            })
        }
    }
    pub(super) fn start(
        lifecycle: &mut BrowserLifecycle,
        key: &str,
        initial_url: Option<&str>,
        window: &mut Window,
        cx: &mut Context<BrowserLifecycle>,
    ) -> Availability {
        let initial_url = initial_url.unwrap_or("about:blank").to_owned();
        let nonce = page_agent::nonce();
        let agent = page_agent::scripts(&nonce);
        let (page, page_events, receiver) = lifecycle.open_page(nonce, true);
        let (raw, mut events) = match super::super::android::RawWebView::new(
            &initial_url,
            &agent,
            lifecycle.proxy.as_ref(),
        ) {
            Ok(created) => created,
            Err(error) => {
                lifecycle.record_unavailable(error, cx);
                return Availability::Unavailable;
            }
        };
        let Creator::Available(adapter) = &mut lifecycle.creator else {
            return Availability::Unavailable;
        };
        adapter.next_creation_id = adapter.next_creation_id.wrapping_add(1).max(1);
        let id = adapter.next_creation_id;
        lifecycle.slots.insert(
            key.to_owned(),
            WebViewSlot::Creating {
                id,
                pending_url: Some(initial_url.clone()),
            },
        );
        cx.spawn_in(window, async move |this, cx| {
            let created = futures::future::select(
                Box::pin(events.next()),
                Box::pin(cx.background_executor().timer(Duration::from_secs(10))),
            )
            .await;
            let result = match created {
                futures::future::Either::Left((Some(event), _)) if event.kind == 7 => Ok(()),
                futures::future::Either::Left((Some(event), _)) => Err(event.message),
                _ => Err("Android WebView creation timed out or was cancelled".into()),
            };
            let _ = this.update(cx, |lifecycle, cx| {
                if !lifecycle.owner_is_live() || !lifecycle.has_creation(id) {
                    return;
                }
                match result {
                    Err(error) => lifecycle.record_unavailable(error, cx),
                    Ok(()) => {
                        let Some((key, pending_url)) = lifecycle.remove_creation(id) else {
                            return;
                        };
                        if let Some(url) = pending_url
                            && url != initial_url
                        {
                            let _ = raw.load_url(&url);
                        }
                        let id = page.id;
                        let view = cx.new(|cx| WebView::new(raw, events, page_events, cx));
                        cx.observe(&view, |_, _, cx| cx.notify()).detach();
                        lifecycle
                            .slots
                            .insert(key, WebViewSlot::Ready { view, page });
                        lifecycle.watch_page(id, receiver, cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        Availability::Starting
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Weak;

    use gpui::{AppContext as _, TestAppContext};

    use super::BrowserLifecycle;

    #[gpui::test]
    fn each_panel_keeps_the_page_it_shows(cx: &mut TestAppContext) {
        let (left, right) = (cx.new(|_| ()).entity_id(), cx.new(|_| ()).entity_id());
        let lifecycle = cx
            .new(|_| BrowserLifecycle::new(Weak::new(), gpui::WeakEntity::new_invalid(), Ok(None)));
        lifecycle.update(cx, |lifecycle, cx| {
            lifecycle.show_for(left, Some("thread-1"), cx);
            lifecycle.show_for(right, Some("thread-2"), cx);
            assert!(lifecycle.is_shown("thread-1") && lifecycle.is_shown("thread-2"));

            lifecycle.show_for(left, Some("thread-3"), cx);
            assert!(!lifecycle.is_shown("thread-1"));
            assert!(lifecycle.is_shown("thread-2") && lifecycle.is_shown("thread-3"));

            lifecycle.hide_except(right, None, cx);
            assert!(!lifecycle.is_shown("thread-2"));
            assert!(lifecycle.is_shown("thread-3"));

            lifecycle.forget_owner(left, cx);
            assert!(!lifecycle.is_shown("thread-3"));
        });
    }
}

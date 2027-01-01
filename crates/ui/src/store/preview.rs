use crate::ui_prelude::*;
use std::collections::HashMap;

use tcode_protocol::{
    Command, DevServer, PreviewClient, PreviewSession, PreviewTab, ServerEvent, Subscription, Topic,
};

use super::WorkspaceStore;
use super::thread::Revision;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewReleased {
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PreviewPlace {
    Here,
    Elsewhere(String),
    Settling,
}

impl PreviewReplica {
    pub(super) fn client_id(&self) -> &str {
        &self.client.id
    }
}

pub(super) struct PreviewReplica {
    client: PreviewClient,
    offered: bool,
    sessions: HashMap<String, HeldPreview>,
    dev_servers: HashMap<String, DevServersShown>,
}

struct DevServersShown {
    shown: usize,
    servers: Option<Vec<DevServer>>,
    revision: Model<Revision>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LocalPage {
    Absent,
    Parked,
    Rendering,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Claim {
    IfFree,
    TakeOver,
}

struct HeldPreview {
    session: PreviewSession,
    replicated: bool,
    page: LocalPage,
    claim: Option<Claim>,
    revision: Model<Revision>,
}

impl HeldPreview {
    fn release(&mut self, cx: &mut ModelCx<WorkspaceStore>) {
        if self.page != LocalPage::Absent {
            self.page = LocalPage::Absent;
            cx.emit(PreviewReleased {
                session_id: self.session.session_id.clone(),
            });
        }
    }

    fn update(
        &mut self,
        session: &PreviewSession,
        elsewhere: bool,
        cx: &mut ModelCx<WorkspaceStore>,
    ) {
        if self.page == LocalPage::Rendering {
            self.session.renderer.clone_from(&session.renderer);
            self.session.user_acted_since_snapshot = session.user_acted_since_snapshot;
        } else {
            if self.page == LocalPage::Parked && (elsewhere || session.tabs != self.session.tabs) {
                self.release(cx);
            }
            self.session.clone_from(session);
        }
        self.replicated = true;
    }
}

impl PreviewReplica {
    pub(super) fn new(name: String, on_host: bool) -> Self {
        Self {
            client: PreviewClient {
                id: uuid::Uuid::new_v4().to_string(),
                name,
                on_host,
            },
            offered: false,
            sessions: HashMap::new(),
            dev_servers: HashMap::new(),
        }
    }

    pub(super) fn withdraw(&mut self, cx: &mut ModelCx<WorkspaceStore>) {
        self.offered = false;
        for (_, mut held) in self.sessions.drain() {
            held.release(cx);
        }
    }

    fn held(&mut self, session_id: &str, cx: &mut ClientUi) -> &mut HeldPreview {
        self.sessions
            .entry(session_id.to_owned())
            .or_insert_with(|| HeldPreview {
                session: PreviewSession {
                    session_id: session_id.to_owned(),
                    ..PreviewSession::default()
                },
                replicated: false,
                page: LocalPage::Absent,
                claim: None,
                revision: Revision::new(cx),
            })
    }
}

fn topic(session_id: &str) -> Topic {
    Topic::PreviewSession {
        session_id: session_id.to_owned(),
    }
}

fn dev_servers_topic(session_id: &str) -> Topic {
    Topic::DevServers {
        session_id: session_id.to_owned(),
    }
}

impl WorkspaceStore {
    pub(super) fn offer_preview(&mut self) {
        self.preview.offered = true;
        let _ = self.host.subscribe(Subscription::new(Topic::Preview {
            client: self.preview.client.clone(),
        }));
    }

    pub(super) fn rename_preview_client(&mut self, name: String) {
        if !self.preview.offered || self.preview.client.name == name {
            self.preview.client.name = name;
            return;
        }
        let id = self.preview.client.id.clone();
        let on_host = self.preview.client.on_host;
        let old = std::mem::replace(
            &mut self.preview.client,
            PreviewClient { id, name, on_host },
        );
        self.offer_preview();
        let _ = self
            .host
            .unsubscribe(Subscription::new(Topic::Preview { client: old }));
    }

    pub(super) fn follow_preview(&mut self, session_id: &str, cx: &mut ClientUi) {
        if self.offers_preview() {
            self.preview.held(session_id, cx);
            let _ = self.host.subscribe(Subscription::new(topic(session_id)));
        }
    }

    pub(super) fn unfollow_preview(&mut self, session_id: &str, cx: &mut ModelCx<Self>) {
        if self.offers_preview() {
            if let Some(held) = self.preview.sessions.get_mut(session_id)
                && held.page != LocalPage::Rendering
            {
                held.release(cx);
                held.replicated = false;
                held.claim = None;
            }
            let _ = self.host.unsubscribe(Subscription::new(topic(session_id)));
        }
    }

    pub(super) fn apply_preview_event(
        &mut self,
        topic: &Topic,
        event: &ServerEvent,
        cx: &mut ModelCx<Self>,
    ) -> Option<Vec<String>> {
        match (topic, event) {
            (
                Topic::PreviewSession { session_id },
                ServerEvent::PreviewSessionReplaced(session),
            ) if self.preview.offered => {
                let elsewhere = session
                    .renderer
                    .as_ref()
                    .is_some_and(|renderer| renderer.id != self.preview.client.id);
                let held = self.preview.held(session_id, cx);
                if held.claim != Some(Claim::TakeOver) {
                    held.claim = None;
                    if held.page == LocalPage::Rendering
                        && (elsewhere || session.renderer.is_none())
                    {
                        held.page = LocalPage::Parked;
                    }
                }
                held.update(session, elsewhere, cx);
                Some(vec![session_id.clone()])
            }
            (Topic::Preview { .. }, ServerEvent::PreviewRenderingReplaced(sessions))
                if self.preview.offered =>
            {
                let mut changed = Vec::new();
                for session in sessions {
                    let id = &session.session_id;
                    let held = self.preview.held(id, cx);
                    held.claim = None;
                    held.update(session, false, cx);
                    held.page = LocalPage::Rendering;
                    changed.push(id.clone());
                }
                for (id, held) in &mut self.preview.sessions {
                    if held.page == LocalPage::Rendering
                        && held.claim != Some(Claim::TakeOver)
                        && !sessions.iter().any(|session| session.session_id == *id)
                    {
                        if self.threads.get(id).is_some_and(|thread| thread.open) {
                            held.page = LocalPage::Parked;
                        } else {
                            held.release(cx);
                        }
                        changed.push(id.clone());
                    }
                }
                Some(changed)
            }
            (Topic::DevServers { session_id }, ServerEvent::DevServersReplaced(servers)) => {
                if let Some(shown) = self.preview.dev_servers.get_mut(session_id) {
                    shown.servers = Some(servers.clone());
                    Revision::bump(&shown.revision, cx);
                }
                Some(Vec::new())
            }
            _ => None,
        }
    }

    pub(crate) fn show_dev_servers(&mut self, session_id: &str, cx: &mut ClientUi) {
        if !self.scope.is_full() {
            return;
        }
        let shown = self
            .preview
            .dev_servers
            .entry(session_id.to_owned())
            .or_insert_with(|| DevServersShown {
                shown: 0,
                servers: None,
                revision: Revision::new(cx),
            });
        shown.shown += 1;
        if shown.shown == 1 {
            let _ = self
                .host
                .subscribe(Subscription::new(dev_servers_topic(session_id)));
        }
    }

    pub(crate) fn hide_dev_servers(&mut self, session_id: &str) {
        let Some(shown) = self.preview.dev_servers.get_mut(session_id) else {
            return;
        };
        shown.shown -= 1;
        if shown.shown == 0 {
            self.preview.dev_servers.remove(session_id);
            let _ = self
                .host
                .unsubscribe(Subscription::new(dev_servers_topic(session_id)));
        }
    }

    #[cfg(preview_backend)]
    pub(crate) fn dev_servers(&self, session_id: &str, cx: &ClientUi) -> Option<Vec<DevServer>> {
        let shown = self.preview.dev_servers.get(session_id)?;
        Revision::watch(&shown.revision, cx);
        shown.servers.clone()
    }

    pub(super) fn bump_preview(&self, session_id: &str, cx: &mut ClientUi) {
        if let Some(held) = self.preview.sessions.get(session_id) {
            Revision::bump(&held.revision, cx);
        }
    }

    pub(crate) fn renders_preview(&self, session_id: &str) -> bool {
        self.preview
            .sessions
            .get(session_id)
            .is_some_and(|held| held.page == LocalPage::Rendering)
    }

    pub(crate) fn preview_place(&self, session_id: &str, cx: &ClientUi) -> PreviewPlace {
        let Some(held) = self.preview.sessions.get(session_id) else {
            return PreviewPlace::Settling;
        };
        Revision::watch(&held.revision, cx);
        if held.page == LocalPage::Rendering {
            return PreviewPlace::Here;
        }
        match &held.session.renderer {
            Some(renderer) if held.replicated && renderer.id != self.preview.client.id => {
                PreviewPlace::Elsewhere(renderer.name.clone())
            }
            _ => PreviewPlace::Settling,
        }
    }

    pub(crate) fn claim_preview(&mut self, session_id: &str) {
        let Some(held) = self.preview.sessions.get_mut(session_id) else {
            return;
        };
        if !self.preview.offered
            || !held.replicated
            || held.page == LocalPage::Rendering
            || held.claim.is_some()
            || held.session.renderer.is_some()
        {
            return;
        }
        held.claim = Some(Claim::IfFree);
        self.dispatch(Command::ShowPreviewHere {
            session_id: session_id.to_owned(),
            client_id: self.preview.client.id.clone(),
            take_over: false,
        });
    }

    pub(crate) fn show_preview_here(&mut self, session_id: &str, cx: &mut ModelCx<Self>) {
        if !self.preview.offered || self.renders_preview(session_id) {
            return;
        }
        let held = self.preview.held(session_id, cx);
        held.page = LocalPage::Rendering;
        held.claim = Some(Claim::TakeOver);
        self.dispatch(Command::ShowPreviewHere {
            session_id: session_id.to_owned(),
            client_id: self.preview.client.id.clone(),
            take_over: true,
        });
        self.bump_preview(session_id, cx);
        cx.changed();
    }

    pub(crate) fn report_preview_input(&mut self, session_id: &str) {
        if self.renders_preview(session_id) {
            self.dispatch(Command::ReportPreviewInput {
                session_id: session_id.to_owned(),
                client_id: self.preview.client.id.clone(),
            });
        }
    }

    #[cfg(preview_backend)]
    pub(crate) fn report_page_input(&mut self, key: &str) {
        let session_id = self.preview_session_of(key);
        self.report_preview_input(&session_id);
    }

    fn preview_session_of(&self, key: &str) -> String {
        self.threads
            .iter()
            .find(|(_, thread)| {
                thread
                    .destination
                    .as_ref()
                    .is_some_and(|destination| destination.preference_key() == key)
            })
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| key.to_owned())
    }

    fn preview_tab(&self, key: &str) -> Option<&PreviewTab> {
        self.preview
            .sessions
            .get(&self.preview_session_of(key))?
            .session
            .tabs
            .first()
    }

    fn edit_preview_tabs(
        &mut self,
        key: &str,
        edit: impl FnOnce(&mut Vec<PreviewTab>),
        cx: &mut ModelCx<Self>,
    ) {
        let session_id = self.preview_session_of(key);
        if matches!(
            self.preview_place(&session_id, cx),
            PreviewPlace::Elsewhere(_)
        ) {
            return;
        }
        let held = self.preview.held(&session_id, cx);
        let before = held.session.tabs.clone();
        edit(&mut held.session.tabs);
        held.session
            .tabs
            .retain(|tab| tab.url.is_some() || tab.canvas.is_some());
        if held.session.tabs == before {
            return;
        }
        let tabs = held.session.tabs.clone();
        if self.renders_preview(&session_id) {
            self.dispatch(Command::ReportPreviewTabs {
                session_id: session_id.clone(),
                client_id: self.preview.client.id.clone(),
                tabs,
            });
        }
        self.bump_preview(&session_id, cx);
        cx.changed();
    }

    pub fn preview_url(&self, key: &str) -> Option<String> {
        self.preview_tab(key)?.url.clone()
    }

    pub fn set_preview_url(&mut self, key: &str, url: String, cx: &mut ModelCx<Self>) {
        self.edit_preview_tabs(
            key,
            |tabs| match tabs.first_mut() {
                Some(tab) => tab.url = Some(url),
                None => tabs.push(PreviewTab {
                    url: Some(url),
                    canvas: None,
                }),
            },
            cx,
        );
    }

    pub fn preview_canvas(&self, key: &str) -> Option<(u32, u32)> {
        self.preview_tab(key)?.canvas
    }

    pub fn set_preview_canvas(
        &mut self,
        key: &str,
        canvas: Option<(u32, u32)>,
        cx: &mut ModelCx<Self>,
    ) {
        self.edit_preview_tabs(
            key,
            |tabs| match tabs.first_mut() {
                Some(tab) => tab.canvas = canvas,
                None => tabs.push(PreviewTab { url: None, canvas }),
            },
            cx,
        );
    }

    pub fn clear_preview_chrome(&mut self, key: &str, cx: &mut ModelCx<Self>) {
        self.edit_preview_tabs(key, Vec::clear, cx);
    }
}

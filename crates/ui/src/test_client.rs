use std::cell::RefCell;
use std::collections::HashMap;
use std::net::IpAddr;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext as _, Entity, Render, Task, TestAppContext, VisualTestContext, Window};
use tcode_client::{
    ConnectionState, HostLink,
    host::{ClientHost, ClientPreferences, DroppedFiles, FileFailure, HostFuture, Transport},
    outbox::Storage,
    pairing::{PairError, PairInvite, PairedHost},
    speech::SpeechRecognizer,
};

type PairFn = Box<dyn Fn(PairInvite, Option<IpAddr>) -> Result<PairedHost, PairError>>;

pub(crate) struct TestHost {
    pub name: String,
    pub id: String,
    pub platform: Option<String>,
    pub fixed_machine: bool,
    pub supports_qr: bool,
    pub expect_host_id: Option<String>,
    pub speech: Option<Rc<dyn SpeechRecognizer>>,
    pub outbox: Option<Arc<dyn Storage>>,
    pub drops: Option<async_channel::Receiver<DroppedFiles>>,
    pub hosts: RefCell<Vec<PairedHost>>,
    pub preferences: RefCell<ClientPreferences>,
    pub last_host_id: RefCell<Option<String>>,
    pub transports: RefCell<HashMap<String, Vec<Transport>>>,
    pub fallback_transports: RefCell<Vec<Transport>>,
    pub pairs: RefCell<Option<PairedHost>>,
    pub pair_fn: Option<PairFn>,
    pub pair_error: Option<&'static str>,
    pub watchers: RefCell<Vec<async_channel::Sender<()>>>,
}

impl Default for TestHost {
    fn default() -> Self {
        Self {
            name: "Desktop".into(),
            id: "desktop".into(),
            platform: None,
            fixed_machine: false,
            supports_qr: false,
            expect_host_id: None,
            speech: None,
            outbox: None,
            drops: None,
            hosts: RefCell::new(Vec::new()),
            preferences: RefCell::new(ClientPreferences::default()),
            last_host_id: RefCell::new(None),
            transports: RefCell::new(HashMap::new()),
            fallback_transports: RefCell::new(Vec::new()),
            pairs: RefCell::new(None),
            pair_fn: None,
            pair_error: None,
            watchers: RefCell::new(Vec::new()),
        }
    }
}

impl TestHost {
    pub(crate) fn named(name: &str, id: &str) -> Self {
        Self {
            name: name.into(),
            id: id.into(),
            ..Default::default()
        }
    }

    pub(crate) fn with_hosts(self, hosts: Vec<PairedHost>) -> Self {
        *self.hosts.borrow_mut() = hosts;
        self
    }

    pub(crate) fn with_preferences(self, preferences: ClientPreferences) -> Self {
        *self.preferences.borrow_mut() = preferences;
        self
    }

    pub(crate) fn with_last_host_id(self, host_id: impl Into<String>) -> Self {
        *self.last_host_id.borrow_mut() = Some(host_id.into());
        self
    }

    pub(crate) fn with_transports(self, transports: Vec<Transport>) -> Self {
        *self.fallback_transports.borrow_mut() = transports;
        self
    }

    pub(crate) fn with_pair_fn(
        mut self,
        f: impl Fn(PairInvite, Option<IpAddr>) -> Result<PairedHost, PairError> + 'static,
    ) -> Self {
        self.pair_fn = Some(Box::new(f));
        self
    }

    pub(crate) fn offer_transport(&self, host_id: &str, transport: Transport) {
        self.transports
            .borrow_mut()
            .entry(host_id.to_owned())
            .or_default()
            .push(transport);
    }

    pub(crate) fn set_next_pair(&self, paired: PairedHost) {
        *self.pairs.borrow_mut() = Some(paired);
    }
}

impl ClientHost for TestHost {
    fn speech_recognizer(&self) -> Option<Rc<dyn SpeechRecognizer>> {
        self.speech.clone()
    }
    fn outbox_storage(&self, _: &str) -> Option<Arc<dyn Storage>> {
        self.outbox.clone()
    }
    fn dropped_files(&self) -> Option<async_channel::Receiver<DroppedFiles>> {
        self.drops.clone()
    }
    fn device_name(&self) -> String {
        self.name.clone()
    }
    fn device_id(&self) -> Result<String, FileFailure> {
        Ok(self.id.clone())
    }
    fn device_platform(&self) -> Option<String> {
        self.platform.clone()
    }
    fn fixed_machine(&self) -> bool {
        self.fixed_machine
    }
    fn supports_qr(&self) -> bool {
        self.supports_qr
    }
    fn load_preferences(&self) -> Result<ClientPreferences, FileFailure> {
        Ok(self.preferences.borrow().clone())
    }
    fn save_preferences(&self, preferences: &ClientPreferences) -> Result<(), FileFailure> {
        *self.preferences.borrow_mut() = preferences.clone();
        Ok(())
    }
    fn load_hosts(&self) -> Result<Vec<PairedHost>, FileFailure> {
        Ok(self.hosts.borrow().clone())
    }
    fn save_hosts(&self, hosts: &[PairedHost]) -> Result<(), FileFailure> {
        *self.hosts.borrow_mut() = hosts.to_vec();
        for watcher in self.watchers.borrow().iter() {
            let _ = watcher.try_send(());
        }
        Ok(())
    }
    fn saved_hosts_changes(&self) -> Option<async_channel::Receiver<()>> {
        let (watcher, changes) = async_channel::unbounded();
        self.watchers.borrow_mut().push(watcher);
        Some(changes)
    }
    fn last_host_id(&self) -> Option<String> {
        self.last_host_id.borrow().clone()
    }
    fn set_last_host_id(&self, host_id: Option<&str>) {
        if let Some(expected) = &self.expect_host_id {
            assert_eq!(host_id, Some(expected.as_str()));
        }
        *self.last_host_id.borrow_mut() = host_id.map(str::to_owned);
    }
    fn pair(
        &self,
        invite: PairInvite,
        address: Option<IpAddr>,
    ) -> HostFuture<'_, Result<PairedHost, PairError>> {
        if let Some(f) = &self.pair_fn {
            let result = f(invite, address);
            return Box::pin(async move { result });
        }
        if let Some(paired) = self.pairs.borrow_mut().take() {
            return Box::pin(async move { Ok(paired) });
        }
        panic!("{}", self.pair_error.unwrap_or("unexpected pair call"));
    }
    fn connect(&self, host: &PairedHost) -> Transport {
        if let Some(expected) = &self.expect_host_id {
            assert_eq!(host.host_id, *expected);
        }
        let mut by_host = self.transports.borrow_mut();
        if let Some(queue) = by_host.get_mut(&host.host_id)
            && !queue.is_empty()
        {
            return queue.remove(0);
        }
        let mut fallback = self.fallback_transports.borrow_mut();
        assert!(
            !fallback.is_empty(),
            "an unexpected connection to {}",
            host.host_id
        );
        fallback.remove(0)
    }
}

pub(crate) fn init(cx: &mut App) {
    crate::theme::init(cx);
    attach(Rc::new(TestHost::default()), true, cx);
}

pub(crate) fn dictate_with(recognizer: Rc<dyn SpeechRecognizer>, cx: &mut App) {
    attach(
        Rc::new(TestHost {
            speech: Some(recognizer),
            ..Default::default()
        }),
        true,
        cx,
    );
}

pub(crate) fn attach(host: Rc<dyn ClientHost>, local: bool, cx: &mut App) {
    cx.set_global(crate::attachment::ClientAttachment::new(
        host,
        local,
        crate::shell::request_host,
    ));
}

pub(crate) fn paired_host(host_id: &str, name: &str) -> PairedHost {
    PairedHost {
        host_id: host_id.into(),
        name: name.into(),
        traverse: Vec::new(),
        relay: None,
        addrs: Vec::new(),
        last_connected_unix: None,
        group_id: None,
        group_name: None,
        label: None,
        space_id: None,
        space_name: None,
    }
}

pub(crate) fn transport_pair() -> (
    Transport,
    async_channel::Receiver<String>,
    async_channel::Sender<String>,
    async_channel::Sender<ConnectionState>,
) {
    let (to_host, outgoing) = async_channel::unbounded();
    let (incoming, from_host) = async_channel::unbounded();
    let (states, state) = async_channel::unbounded();
    let transport = Transport {
        originals: None,
        to_host: to_host.into(),
        from_host,
        state,
        current_host: None,
    };
    (transport, outgoing, incoming, states)
}

pub(crate) fn push_request_event(
    incoming: &async_channel::Sender<String>,
    request_id: Option<u64>,
    topic: tcode_protocol::Topic,
    event: tcode_protocol::ServerEvent,
) {
    incoming
        .try_send(
            tcode_protocol::encode_line(&tcode_protocol::HostMessage::Event(
                tcode_protocol::EventEnvelope {
                    request_id,
                    topic,
                    event,
                },
            ))
            .unwrap(),
        )
        .unwrap();
}

pub(crate) fn push_event(
    incoming: &async_channel::Sender<String>,
    topic: tcode_protocol::Topic,
    event: tcode_protocol::ServerEvent,
) {
    push_request_event(incoming, None, topic, event);
}

pub(crate) fn push_ack(
    incoming: &async_channel::Sender<String>,
    id: u64,
    result: Result<tcode_protocol::CommandResponse, tcode_protocol::ProtocolError>,
) {
    incoming
        .try_send(
            tcode_protocol::encode_line(&tcode_protocol::HostMessage::Ack { id, result }).unwrap(),
        )
        .unwrap();
}

pub(crate) fn push_query(
    incoming: &async_channel::Sender<String>,
    id: u64,
    result: Result<tcode_protocol::QueryResponse, tcode_protocol::ProtocolError>,
) {
    incoming
        .try_send(
            tcode_protocol::encode_line(&tcode_protocol::HostMessage::QueryResult { id, result })
                .unwrap(),
        )
        .unwrap();
}

pub(crate) fn poll_link(link: &HostLink) {
    let mut pump = std::pin::pin!(link.pump());
    let mut task_cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(std::future::Future::poll(pump.as_mut(), &mut task_cx).is_pending());
}

pub(crate) fn manual_store(
    attachment: crate::store::WorkspaceAttachment,
    cx: &mut TestAppContext,
) -> (
    Entity<crate::store::WorkspaceStore>,
    async_channel::Receiver<String>,
    async_channel::Sender<String>,
    HostLink,
) {
    cx.update(init);
    let (to_host, outgoing) = async_channel::unbounded();
    let (incoming, from_host) = async_channel::unbounded();
    let link = HostLink::new(to_host, from_host);
    let store = cx.new(|cx| {
        crate::store::WorkspaceStore::new_attached(link.clone(), attachment, None, None, cx)
    });
    crate::store::tests::seed_full_scope(&store, &incoming, Vec::new(), cx);
    (store, outgoing, incoming, link)
}

pub(crate) fn unseeded_store(
    attachment: crate::store::WorkspaceAttachment,
    cx: &mut TestAppContext,
) -> (
    Entity<crate::store::WorkspaceStore>,
    async_channel::Receiver<String>,
    async_channel::Sender<String>,
    HostLink,
    Task<()>,
) {
    cx.update(init);
    let (to_host, outgoing) = async_channel::unbounded();
    let (incoming, from_host) = async_channel::unbounded();
    let link = HostLink::new(to_host, from_host);
    let pump_link = link.clone();
    let pump = cx
        .background_executor
        .spawn(async move { pump_link.pump().await });
    let store = cx.new(|cx| {
        crate::store::WorkspaceStore::new_attached(link.clone(), attachment, None, None, cx)
    });
    (store, outgoing, incoming, link, pump)
}

pub(crate) fn scripted_store(
    attachment: crate::store::WorkspaceAttachment,
    cx: &mut TestAppContext,
) -> (
    Entity<crate::store::WorkspaceStore>,
    async_channel::Receiver<String>,
    async_channel::Sender<String>,
    HostLink,
    Task<()>,
) {
    let (store, outgoing, incoming, link, pump) = unseeded_store(attachment, cx);
    crate::store::tests::seed_full_scope(&store, &incoming, Vec::new(), cx);
    (store, outgoing, incoming, link, pump)
}

pub(crate) fn add_root_view<V: Render + 'static>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> (Entity<V>, &mut VisualTestContext) {
    let captured = Rc::new(RefCell::new(None));
    let slot = captured.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| {
        let view = build(window, cx);
        *slot.borrow_mut() = Some(view.clone());
        gpui_base::Root::new(view, window, cx)
    });
    let view = captured.borrow_mut().take().unwrap();
    (view, cx)
}

pub(crate) fn session_activity() -> tcode_protocol::SessionActivity {
    tcode_protocol::SessionActivity {
        working: false,
        turn_running: false,
        background: Default::default(),
        unsettled: 0,
        wakes: Default::default(),
        waiting_for_approval: false,
        waiting_for_input: false,
        asking: Vec::new(),
        settle_blocked: false,
        failed: false,
        unread: false,
        last_activity_at: None,
        fork: tcode_protocol::ForkAvailability::Available,
        agent: None,
        latest_activity: None,
    }
}

pub(crate) fn session_status(
    session: &str,
    cwd: &std::path::Path,
) -> tcode_protocol::SessionStatus {
    tcode_protocol::SessionStatus {
        session_id: session.into(),
        title: "Compact panel".into(),
        cwd: cwd.to_path_buf(),
        attachments_dir: cwd.to_path_buf(),
        provider: agent::ProviderKind::ClaudeCode,
        requested_model: None,
        requested_profile_id: None,
        collaboration_id: None,
        acp_agent_id: None,
        project_id: None,
        queued_messages: Vec::new(),
        background_tasks: Vec::new(),
        native_subagents: Vec::new(),
        review_comment_drafts: Vec::new(),
        terminals: Vec::new(),
        active_terminal_id: None,
        terminal_splits: Vec::new(),
        terminal_contexts: Vec::new(),
        terminal_open: false,
        terminal_height: 240.,
        delivery_in_flight: None,
        activity: session_activity(),
        preparing_turn: false,
        stopping: false,
        stopping_since: None,
        turn_retry: None,
        goal: None,
        goal_control: None,
        manual_compaction: false,
        background_control: None,
        harness_option_labels: false,
        rewind: None,
        fork_at: None,
        queue_held: false,
        checkout_blocked: false,
        conversation_read_only: false,
        terminal_limit_reached: false,
        terminal_split_available: false,
        usage: None,
        context_window: None,
        running_turn: None,
        pending_approvals: Vec::new(),
        pending_user_input: None,
        child_requests: Vec::new(),
        steering_supported: false,
        provider_option_descriptors: agent::permission_control(agent::ProviderKind::ClaudeCode)
            .into_iter()
            .collect(),
        provider_option_selections: Vec::new(),
        provider_option_unconfirmed: Vec::new(),
        provider_option_requested_selections: Vec::new(),
        running_model: None,
        model_unconfirmed: false,
        provider_commands: Vec::new(),
        git_branch: None,
        branches: Vec::new(),
        draft: false,
        draft_workspace: Default::default(),
        worktree: None,
        preparing_worktree: false,
        relay_confirmation: None,
        model_pending_restart: false,
        options_pending_restart: false,
        injected_tools: None,
        control: None,
    }
}

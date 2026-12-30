use super::*;
use std::cell::RefCell;
use std::ops::Deref;
use std::rc::{Rc, Weak};
use tcode_client::attachment::AttachmentPolicy;

macro_rules! extract {
    ($expr:expr, $pat:pat => $out:expr) => {
        match $expr {
            $pat => $out,
            __other => panic!("expected {}, got {__other:?}", stringify!($pat)),
        }
    };
}
pub(crate) use extract;

use crate::host::HostFn;
use tcode_protocol::{
    ClientMessage, ClientPayload, Command, CommandResponse, HostMessage, Principal, Query,
    Subscription, decode_host_line,
};

#[derive(Default)]
pub(super) struct ClientView {
    statuses: HashMap<String, SessionStatus>,
    records: HashMap<String, Vec<StoredEvent>>,
    sessions: HashMap<String, SessionMeta>,
    activity: HashMap<String, SessionActivity>,
    title_generating: HashSet<String>,
    worktree_shared: HashSet<String>,
    acks: HashMap<u64, Result<CommandResponse, ProtocolError>>,
    answers: HashMap<u64, Result<QueryResponse, ProtocolError>>,
    notifications: Vec<RuntimeEvent>,
    providers: Option<ProvidersStatus>,
}

impl ClientView {
    fn apply(&mut self, message: HostMessage) {
        let envelope = match message {
            HostMessage::Ack { id, result } => {
                self.acks.insert(id, result);
                return;
            }
            HostMessage::QueryResult { id, result } => {
                self.answers.insert(id, result);
                return;
            }
            HostMessage::Event(envelope) => envelope,
            HostMessage::Resubscribe => return,
        };
        match (envelope.topic, envelope.event) {
            (Topic::SessionStatus { session_id }, ServerEvent::SessionStatusReplaced(status)) => {
                self.statuses.insert(session_id, *status);
            }
            (
                Topic::SessionStatus { session_id },
                ServerEvent::SessionUsageChanged {
                    usage,
                    context_window,
                },
            ) => {
                if let Some(status) = self.statuses.get_mut(&session_id) {
                    status.usage = usage;
                    status.context_window = context_window;
                }
            }
            (Topic::SessionEvents { session_id }, ServerEvent::SessionSnapshot { records, .. }) => {
                self.records.insert(session_id, records);
            }
            (Topic::SessionEvents { session_id }, ServerEvent::SessionEvent(record)) => {
                self.records.entry(session_id).or_default().push(record);
            }
            (Topic::Index, ServerEvent::IndexSnapshot(snapshot)) => {
                self.sessions = snapshot
                    .sessions
                    .into_iter()
                    .map(|meta| (meta.id.clone(), meta))
                    .collect();
                self.activity = snapshot.summary.activity;
                self.title_generating = snapshot.summary.title_generating;
                self.worktree_shared = snapshot.summary.worktree_shared;
            }
            (Topic::Index, ServerEvent::IndexUpsertSession(meta)) => {
                self.sessions.insert(meta.id.clone(), *meta);
            }
            (Topic::Index, ServerEvent::IndexRemoveSession { session_id }) => {
                self.sessions.remove(&session_id);
            }
            (Topic::Index, ServerEvent::IndexSummaryReplaced(summary)) => {
                self.activity.extend(summary.activity);
                self.title_generating = summary.title_generating;
                self.worktree_shared = summary.worktree_shared;
            }
            (Topic::Index, ServerEvent::IndexActivitiesChanged { upserts, removed }) => {
                self.activity.extend(upserts);
                for id in removed {
                    self.activity.remove(&id);
                }
            }
            (Topic::Providers, ServerEvent::ProvidersReplaced(providers)) => {
                self.providers = Some(*providers);
            }
            (
                Topic::Providers,
                ServerEvent::ProviderUsageChanged {
                    provider_usage,
                    usage_checking,
                },
            ) => {
                if let Some(providers) = &mut self.providers {
                    providers.provider_usage = provider_usage;
                    providers.usage_checking = usage_checking;
                }
            }
            (_, ServerEvent::Runtime(notification)) => self.notifications.push(notification),
            _ => {}
        }
    }

    fn hold(&mut self, page: tcode_protocol::SessionPage) {
        self.activity.extend(page.activity);
        self.worktree_shared.extend(page.worktree_shared);
        self.sessions.extend(
            page.sessions
                .into_iter()
                .map(|meta| (meta.id.clone(), meta)),
        );
    }

    pub(super) fn status(&self, session_id: &str) -> &SessionStatus {
        self.statuses
            .get(session_id)
            .unwrap_or_else(|| panic!("no status of {session_id} reached the client"))
    }

    pub(super) fn has_status(&self, session_id: &str) -> bool {
        self.statuses.contains_key(session_id)
    }

    pub(super) fn records(&self, session_id: &str) -> &[StoredEvent] {
        self.records.get(session_id).map_or(&[], Vec::as_slice)
    }

    pub(super) fn timeline(&self, session_id: &str) -> Timeline {
        Timeline::fold_stored(self.records(session_id))
    }

    pub(super) fn session(&self, session_id: &str) -> Option<&SessionMeta> {
        self.sessions.get(session_id)
    }

    pub(super) fn sessions(&self) -> impl Iterator<Item = &SessionMeta> {
        self.sessions.values()
    }

    pub(super) fn activity(&self, session_id: &str) -> Option<&SessionActivity> {
        self.activity.get(session_id)
    }

    pub(super) fn title_generating(&self, session_id: &str) -> bool {
        self.title_generating.contains(session_id)
    }

    pub(super) fn worktree_shared(&self, session_id: &str) -> bool {
        self.worktree_shared.contains(session_id)
    }

    pub(super) fn mirror(&self, native: &str) -> Option<&SessionMeta> {
        self.sessions
            .values()
            .find(|meta| meta.native_subagent.as_deref() == Some(native))
    }

    pub(super) fn providers(&self) -> &ProvidersStatus {
        self.providers
            .as_ref()
            .expect("the client holds the providers topic")
    }

    pub(super) fn notifications(&self) -> &[RuntimeEvent] {
        &self.notifications
    }
}

enum Arrival<T> {
    Message(HostFn),
    Line(String),
    Other(T),
}

pub(super) fn test_start() -> std::time::SystemTime {
    std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_780_000_000)
}

pub(super) fn test_start_millis() -> u64 {
    test_start()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

pub(super) fn test_clock() -> std::sync::Arc<crate::clock::ManualClock> {
    crate::clock::ManualClock::starting_at(test_start())
}

pub(super) struct TestStore(SessionStore);

impl TestStore {
    pub(super) fn new(prefix: &str) -> Self {
        let root = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        Self(SessionStore::open_at(root).unwrap())
    }

    pub(super) fn thread_in(
        &self,
        id: &str,
        provider: ProviderKind,
        project: &str,
        cwd: &Path,
        edit: impl FnOnce(&mut SessionMeta),
    ) -> SessionMeta {
        stored_thread(self, id, provider, cwd, |m| {
            m.project_id = Some(project.into());
            m.title = format!("Thread {id}");
            edit(m);
        })
    }

    pub(super) fn save_settings(&self, settings: &Settings) {
        tcode_services::settings::SettingsStore::new(self.root().clone())
            .save(settings)
            .unwrap();
    }
}

impl Deref for TestStore {
    type Target = SessionStore;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for TestStore {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.root());
    }
}

pub(super) struct TestAppContext {
    mailbox_tx: smol::channel::Sender<HostFn>,
    mailbox_rx: smol::channel::Receiver<HostFn>,
    outgoing_tx: smol::channel::Sender<String>,
    pub(super) outgoing_rx: smol::channel::Receiver<String>,
    outgoing: Vec<String>,
    view: ClientView,
    next_request: u64,
    domain_diff: Option<DomainDiff>,
    state: Option<Weak<RefCell<TestClientState>>>,
    pub(super) clock: std::sync::Arc<crate::clock::ManualClock>,
}

impl Default for TestAppContext {
    fn default() -> Self {
        let (mailbox_tx, mailbox_rx) = smol::channel::unbounded();
        let (outgoing_tx, outgoing_rx) = smol::channel::unbounded();
        Self {
            mailbox_tx,
            mailbox_rx,
            outgoing_tx,
            outgoing_rx,
            outgoing: Vec::new(),
            view: ClientView::default(),
            next_request: 1 << 32,
            domain_diff: None,
            state: None,
            clock: test_clock(),
        }
    }
}

impl TestAppContext {
    pub(super) fn new_entity(&mut self, state: TestClientState) -> TestEntity {
        assert!(
            self.state.is_none(),
            "a TestAppContext drives one host; start another with a new context"
        );
        let state = Rc::new(RefCell::new(state));
        self.domain_diff = Some(DomainDiff::new(&state.borrow()));
        self.state = Some(Rc::downgrade(&state));
        TestEntity(state)
    }

    pub(super) fn now_millis(&self) -> u64 {
        crate::clock::HostClock::manual(&self.clock).unix_millis()
    }

    pub(super) fn now_secs(&self) -> u64 {
        crate::clock::HostClock::manual(&self.clock).unix_secs()
    }

    pub(super) fn host_cx(&self) -> HostCx {
        HostCx::new(
            self.mailbox_tx.clone(),
            self.outgoing_tx.clone(),
            crate::clock::HostClock::manual(&self.clock),
        )
    }

    pub(super) fn run_until_parked(&mut self) {
        let state = self.state();
        let mut store_flushed = false;

        loop {
            let mut had_work = false;
            while let Ok(message) = self.mailbox_rx.try_recv() {
                had_work = true;
                let mut host_cx = self.host_cx();
                let mut state = state.borrow_mut();
                message(&mut state, &mut host_cx);
                self.after_input(&mut state);
            }
            while let Ok(line) = self.outgoing_rx.try_recv() {
                self.take(line);
                had_work = true;
            }
            if had_work {
                store_flushed = false;
                continue;
            }
            if !store_flushed {
                store_flushed = true;
                if self.flush_store_writer(&state) {
                    continue;
                }
            }
            break;
        }
        self.after_input(&mut state.borrow_mut());
    }

    fn after_input(&mut self, state: &mut TestClientState) {
        let mut host_cx = self.host_cx();
        crate::pipe::after_input(
            state,
            self.domain_diff
                .as_mut()
                .expect("test domain diff must be initialized"),
            &mut host_cx,
        );
        #[cfg(windows)]
        state.terminals.track(&state.host);
    }

    pub(super) fn run_until(&mut self, mut done: impl FnMut(&TestClientState) -> bool) {
        loop {
            self.run_until_parked();
            if done(&self.state().borrow()) {
                return;
            }
            self.wait_for_host(std::future::pending::<()>());
        }
    }

    pub(super) fn run_until_sent<T>(
        &mut self,
        mut pick: impl FnMut(&HostMessage) -> Option<T>,
    ) -> (T, Vec<HostMessage>) {
        let mut sent = Vec::new();
        loop {
            self.run_until_parked();
            let seen = sent.len();
            sent.extend(self.drain_outgoing());
            if let Some(found) = sent[seen..].iter().find_map(&mut pick) {
                return (found, sent);
            }
            self.wait_for_host(std::future::pending::<()>());
        }
    }

    pub(super) fn run_until_command(
        &mut self,
        commands: &smol::channel::Receiver<SessionCommand>,
    ) -> SessionCommand {
        loop {
            match self.run_until_recv(commands) {
                SessionCommand::ReadAccountUsage { reply } => answer_usage_read(reply),
                command => return command,
            }
        }
    }

    pub(super) fn run_until_recv<T>(&mut self, receiver: &smol::channel::Receiver<T>) -> T {
        loop {
            self.run_until_parked();
            if let Ok(value) = receiver.try_recv() {
                return value;
            }
            match self.wait_for_host(receiver.recv()) {
                None => {}
                Some(Ok(value)) => {
                    self.run_until_parked();
                    return value;
                }
                Some(Err(_)) => panic!("the channel the test waits on closed"),
            }
        }
    }

    pub(super) fn run_next(&mut self) {
        let message = self
            .mailbox_rx
            .recv_blocking()
            .expect("the context holds the mailbox");
        self.run_message(message);
    }

    fn state(&self) -> Rc<RefCell<TestClientState>> {
        self.state
            .as_ref()
            .and_then(Weak::upgrade)
            .expect("test state must outlive its context")
    }

    fn run_message(&mut self, message: HostFn) {
        let state = self.state();
        let mut host_cx = self.host_cx();
        message(&mut state.borrow_mut(), &mut host_cx);
        self.after_input(&mut state.borrow_mut());
        while let Ok(line) = self.outgoing_rx.try_recv() {
            self.take(line);
        }
    }

    pub(super) fn wait_for_host<T>(
        &mut self,
        other: impl std::future::Future<Output = T>,
    ) -> Option<T> {
        let mailbox = self.mailbox_rx.clone();
        let outgoing = self.outgoing_rx.clone();
        let arrival = smol::block_on(smol::future::or(
            smol::future::or(
                async {
                    Arrival::Message(mailbox.recv().await.expect("the context holds the mailbox"))
                },
                async {
                    Arrival::Line(outgoing.recv().await.expect("the context holds the output"))
                },
            ),
            async { Arrival::Other(other.await) },
        ));
        match arrival {
            Arrival::Message(message) => {
                self.run_message(message);
                None
            }
            Arrival::Line(line) => {
                self.take(line);
                None
            }
            Arrival::Other(value) => Some(value),
        }
    }

    pub(super) fn drain_outgoing(&mut self) -> Vec<HostMessage> {
        while let Ok(line) = self.outgoing_rx.try_recv() {
            self.take(line);
        }
        self.outgoing
            .drain(..)
            .map(|line| decode_host_line(&line).expect("decode outgoing host NDJSON"))
            .collect()
    }

    fn take(&mut self, line: String) {
        self.view
            .apply(decode_host_line(&line).expect("decode outgoing host NDJSON"));
        self.outgoing.push(line);
    }

    pub(super) fn seen(&self) -> &ClientView {
        &self.view
    }

    pub(super) fn run_until_seen(&mut self, mut done: impl FnMut(&ClientView) -> bool) {
        loop {
            self.run_until_parked();
            if done(&self.view) {
                return;
            }
            self.wait_for_host(std::future::pending::<()>());
        }
    }

    fn request_id(&mut self) -> u64 {
        self.next_request += 1;
        self.next_request
    }

    fn flush_store_writer(&self, state: &Rc<RefCell<TestClientState>>) -> bool {
        let (tx, rx) = smol::channel::bounded(1);
        {
            let state = state.borrow();
            if state.store_write_receiver.is_some()
                || state.store_writes.try_send(StoreWrite::Flush(tx)).is_err()
            {
                return false;
            }
        }
        let _answered = rx
            .recv_blocking()
            .expect("the store writer ended before it flushed");
        true
    }
}

pub(super) struct TestEntity(Rc<RefCell<TestClientState>>);

impl TestEntity {
    pub(super) fn dispatch_command(&self, cx: &mut TestAppContext, id: u64, command: Command) {
        self.deliver(cx, id, ClientPayload::Command(command));
    }

    pub(super) fn deliver(&self, cx: &mut TestAppContext, id: u64, payload: ClientPayload) {
        self.deliver_as(cx, id, None, None, payload);
    }

    pub(super) fn deliver_keyed(
        &self,
        cx: &mut TestAppContext,
        id: u64,
        key: &str,
        command: Command,
    ) {
        self.deliver_as(
            cx,
            id,
            None,
            Some(key.into()),
            ClientPayload::Command(command),
        );
    }

    fn deliver_as(
        &self,
        cx: &mut TestAppContext,
        id: u64,
        principal: Option<Principal>,
        key: Option<String>,
        payload: ClientPayload,
    ) {
        let message = ClientMessage {
            principal,
            key,
            id,
            payload,
            group: None,
            reach: None,
        };
        self.deliver_message(cx, message, AttachmentPolicy::LOCAL);
    }

    fn deliver_message(
        &self,
        cx: &mut TestAppContext,
        message: ClientMessage,
        policy: AttachmentPolicy,
    ) {
        let mut host_cx = cx.host_cx();
        let mut state = self.0.borrow_mut();
        crate::pipe::handle_client_message(&mut state, &mut host_cx, message, policy);
        cx.after_input(&mut state);
    }

    fn deliver_within(
        &self,
        cx: &mut TestAppContext,
        principal: Principal,
        groups: &[&str],
        payload: ClientPayload,
    ) -> u64 {
        let id = cx.request_id();
        let message = ClientMessage {
            principal: Some(principal),
            key: None,
            id,
            payload,
            group: None,
            reach: Some(groups.iter().map(|group| group.to_string()).collect()),
        };
        self.deliver_message(cx, message, AttachmentPolicy::network());
        id
    }

    pub(super) fn command_within(
        &self,
        cx: &mut TestAppContext,
        groups: &[&str],
        command: Command,
    ) -> Result<CommandResponse, ProtocolError> {
        let payload = ClientPayload::Command(command);
        let id = self.deliver_within(cx, Principal::Full, groups, payload);
        cx.run_until_seen(|view| view.acks.contains_key(&id));
        cx.view.acks.remove(&id).unwrap()
    }

    pub(super) fn query_within(
        &self,
        cx: &mut TestAppContext,
        principal: Principal,
        groups: &[&str],
        query: Query,
    ) -> Result<QueryResponse, ProtocolError> {
        let id = self.deliver_within(cx, principal, groups, ClientPayload::Query(query));
        cx.run_until_seen(|view| view.answers.contains_key(&id));
        cx.view.answers.remove(&id).unwrap()
    }

    fn send_cmd(
        &self,
        cx: &mut TestAppContext,
        principal: Option<Principal>,
        key: Option<String>,
        command: Command,
    ) -> Result<CommandResponse, ProtocolError> {
        let id = cx.request_id();
        self.deliver_as(cx, id, principal, key, ClientPayload::Command(command));
        cx.run_until_seen(|view| view.acks.contains_key(&id));
        cx.view.acks.remove(&id).unwrap()
    }

    fn send_query(
        &self,
        cx: &mut TestAppContext,
        principal: Option<Principal>,
        query: Query,
    ) -> Result<QueryResponse, ProtocolError> {
        let id = cx.request_id();
        self.deliver_as(cx, id, principal, None, ClientPayload::Query(query));
        cx.run_until_seen(|view| view.answers.contains_key(&id));
        cx.view.answers.remove(&id).unwrap()
    }

    pub(super) fn command_keyed(
        &self,
        cx: &mut TestAppContext,
        key: &str,
        command: Command,
    ) -> Result<CommandResponse, ProtocolError> {
        self.send_cmd(cx, None, Some(key.into()), command)
    }

    pub(super) fn command_as(
        &self,
        cx: &mut TestAppContext,
        principal: Principal,
        command: Command,
    ) -> Result<CommandResponse, ProtocolError> {
        self.send_cmd(cx, Some(principal), None, command)
    }

    pub(super) fn query_as(
        &self,
        cx: &mut TestAppContext,
        principal: Principal,
        query: Query,
    ) -> Result<QueryResponse, ProtocolError> {
        self.send_query(cx, Some(principal), query)
    }

    pub(super) fn update<R>(
        &self,
        cx: &mut TestAppContext,
        update: impl FnOnce(&mut TestClientState, &mut HostCx) -> R,
    ) -> R {
        let mut host_cx = cx.host_cx();
        update(&mut self.0.borrow_mut(), &mut host_cx)
    }

    pub(super) fn read<R>(&self, read: impl FnOnce(&TestClientState) -> R) -> R {
        read(&self.0.borrow())
    }

    pub(super) fn command(
        &self,
        cx: &mut TestAppContext,
        command: Command,
    ) -> Result<CommandResponse, ProtocolError> {
        self.send_cmd(cx, None, None, command)
    }

    pub(super) fn cmd_ok(&self, cx: &mut TestAppContext, command: Command) -> CommandResponse {
        self.command(cx, command).unwrap()
    }

    pub(super) fn cmd_err_code(&self, cx: &mut TestAppContext, command: Command) -> String {
        self.command(cx, command).unwrap_err().code
    }

    pub(super) fn patch(
        &self,
        cx: &mut TestAppContext,
        patch: tcode_core::settings::SettingsPatch,
    ) {
        self.cmd_ok(cx, Command::PatchSettings { patch });
    }

    pub(super) fn set_model(
        &self,
        cx: &mut TestAppContext,
        session_id: &str,
        provider: ProviderKind,
        model: Option<&str>,
        profile_id: Option<&str>,
    ) -> Result<CommandResponse, ProtocolError> {
        self.command(
            cx,
            Command::SetActiveModel {
                session_id: session_id.into(),
                provider,
                model: model.map(str::to_owned),
                profile_id: profile_id.map(str::to_owned),
            },
        )
    }

    pub(super) fn control_op(
        &self,
        cx: &mut TestAppContext,
        caller: &str,
        op: control_mcp::ControlOp,
    ) -> Result<serde_json::Value, String> {
        let (reply, response) = smol::channel::bounded(1);
        self.update(cx, |state, cx| {
            state.handle_control_call(caller.into(), op, None, reply, cx)
        });
        cx.run_until_recv(&response)
    }

    pub(super) fn query(
        &self,
        cx: &mut TestAppContext,
        query: Query,
    ) -> Result<QueryResponse, ProtocolError> {
        self.send_query(cx, None, query)
    }

    pub(super) fn subscribe(&self, cx: &mut TestAppContext, topic: Topic) {
        let id = cx.request_id();
        let index = topic == Topic::Index;
        self.deliver(
            cx,
            id,
            ClientPayload::Subscribe(Subscription {
                known_index: None,
                topic,
                after: None,
            }),
        );
        cx.run_until_parked();
        if index {
            let settled = extract!(
                self.query(
                    cx,
                    Query::SettledSessions {
                        scope: Default::default(),
                        before: None,
                        limit: u32::MAX,
                    },
                ),
                Ok(QueryResponse::SettledSessions(settled)) => settled
            );
            for meta in &settled.sessions {
                let family = extract!(
                    self.query(
                        cx,
                        Query::ThreadFamily {
                            session_id: meta.id.clone(),
                        },
                    ),
                    Ok(QueryResponse::ThreadFamily(family)) => family
                );
                cx.view.hold(family);
            }
        }
    }

    pub(super) fn unsubscribe(&self, cx: &mut TestAppContext, topic: Topic) {
        let id = cx.request_id();
        self.deliver(
            cx,
            id,
            ClientPayload::Unsubscribe(Subscription {
                known_index: None,
                topic,
                after: None,
            }),
        );
        cx.run_until_parked();
    }

    pub(super) fn open(&self, cx: &mut TestAppContext, id: &str) {
        self.subscribe(
            cx,
            Topic::SessionStatus {
                session_id: id.into(),
            },
        );
        self.subscribe(
            cx,
            Topic::SessionEvents {
                session_id: id.into(),
            },
        );
        cx.run_until_seen(|view| view.has_status(id) && view.records.contains_key(id));
    }

    pub(super) fn leave(&self, cx: &mut TestAppContext, id: &str) {
        for topic in [
            Topic::SessionStatus {
                session_id: id.into(),
            },
            Topic::SessionEvents {
                session_id: id.into(),
            },
        ] {
            self.unsubscribe(cx, topic);
        }
    }

    pub(super) fn send(&self, cx: &mut TestAppContext, id: &str, text: &str) {
        self.command(
            cx,
            Command::SendTurn {
                session_id: id.into(),
                text: text.into(),
                attachment_paths: Vec::new(),
            },
        )
        .expect("the host takes the message");
    }

    pub(super) fn reopen(&self, cx: &mut TestAppContext, id: &str) {
        self.update(cx, |state, cx| {
            state
                .host
                .residents
                .parked
                .get_mut(id)
                .expect("the thread is parked")
                .timeline = Timeline::default();
            state.select_session(id, cx);
        });
        cx.run_until(|state| {
            state
                .resident(id)
                .is_some_and(|thread| !thread.timeline.entries.is_empty())
        });
    }
}

#[cfg(windows)]
#[derive(Default)]
struct TestTerminals(Vec<smol::channel::Receiver<term::TermEvent>>);

#[cfg(windows)]
impl TestTerminals {
    fn track(&mut self, host: &AppState) {
        for id in host.terminal_projections.keys() {
            let Some(terminal) = host.terminal_handle(*id) else {
                continue;
            };
            let events = terminal.events();
            if !self.0.iter().any(|known| known.same_channel(&events)) {
                self.0.push(events);
            }
        }
    }
}

#[cfg(windows)]
impl Drop for TestTerminals {
    fn drop(&mut self) {
        for events in &self.0 {
            while events.recv_blocking().is_ok() {}
        }
    }
}

pub(super) struct TestClientState {
    pub(super) host: AppState,
    #[cfg(windows)]
    terminals: TestTerminals,
    pub(super) selected: Option<String>,
}
impl std::ops::Deref for TestClientState {
    type Target = AppState;
    fn deref(&self) -> &AppState {
        &self.host
    }
}
impl std::ops::DerefMut for TestClientState {
    fn deref_mut(&mut self) -> &mut AppState {
        &mut self.host
    }
}
impl TestClientState {
    pub(super) fn new(store: SessionStore) -> Self {
        Self {
            host: AppState::new(store).unwrap(),
            #[cfg(windows)]
            terminals: TestTerminals::default(),
            selected: None,
        }
    }
    pub(super) fn selected_session(&self) -> Option<&ActiveSession> {
        self.host.residents.live.get(self.selected.as_deref()?)
    }
    pub(super) fn install_selected(&mut self, session: ActiveSession) {
        let _ = self.take_selected();
        self.selected = Some(session.meta.id.clone());
        self.host
            .residents
            .live
            .insert(session.meta.id.clone(), session);
    }
    pub(super) fn take_selected(&mut self) -> Option<ActiveSession> {
        self.host.residents.live.remove(&self.selected.take()?)
    }
    pub(super) fn park_active(&mut self, cx: &mut HostCx) {
        if let Some(id) = self.selected.take() {
            self.host.park_active(&id, cx);
        }
    }
    pub(super) fn select_session(&mut self, id: &str, cx: &mut HostCx) {
        if self.selected.as_deref() == Some(id) {
            return;
        }
        self.park_active(cx);
        self.host.select_session(id, cx);
        if self.host.resident(id).is_some() {
            self.selected = Some(id.to_string());
        }
    }
    pub(super) fn start_draft(&mut self, project_id: String, cwd: PathBuf, cx: &mut HostCx) {
        self.park_active(cx);
        self.selected = Some(self.host.start_draft(project_id, cwd, cx).unwrap());
    }
}

type Gate = smol::channel::Sender<()>;

#[derive(Clone)]
pub(super) struct Providers {
    started: Arc<std::sync::Mutex<Vec<Played>>>,
    refused: Arc<std::sync::Mutex<Vec<(PathBuf, String)>>>,
    held: Arc<std::sync::Mutex<Option<Vec<Option<Gate>>>>>,
    starts: smol::channel::Receiver<()>,
    start: smol::channel::Sender<()>,
    without_models: Arc<std::sync::atomic::AtomicBool>,
}

impl Default for Providers {
    fn default() -> Self {
        let (start, starts) = smol::channel::unbounded();
        Self {
            without_models: Default::default(),
            started: Default::default(),
            refused: Default::default(),
            held: Default::default(),
            starts,
            start,
        }
    }
}

#[derive(Clone)]
pub(super) struct Played {
    pub(super) provider: ProviderKind,
    pub(super) options: SessionOptions,
    pub(super) commands: smol::channel::Receiver<SessionCommand>,
    pub(super) events: smol::channel::Sender<AgentEvent>,
}

impl Providers {
    pub(super) fn launcher(&self) -> ProviderLauncher {
        let (started, start) = (self.started.clone(), self.start.clone());
        let (refused, held) = (self.refused.clone(), self.held.clone());
        let without_models = self.without_models.clone();
        ProviderLauncher(Arc::new(move |provider, options: SessionOptions| {
            let hold = held.lock().unwrap().as_mut().map(|gates| {
                let (gate, hold) = smol::channel::bounded::<()>(1);
                gates.resize(started.lock().unwrap().len(), None);
                gates.push(Some(gate));
                hold
            });
            let refusal = refused
                .lock()
                .unwrap()
                .iter()
                .find(|(cwd, _)| *cwd == options.cwd)
                .map(|(_, error)| error.clone());
            if let Some(error) = refusal {
                return Box::pin(async move { Err(AgentError::Spawn(error)) });
            }
            if without_models.load(std::sync::atomic::Ordering::Relaxed) {
                return Box::pin(async { Err(AgentError::ModelsNotLoaded("No models.".into())) });
            }
            let (commands, command_rx) = smol::channel::unbounded();
            let (event_tx, events) = smol::channel::unbounded();
            started.lock().unwrap().push(Played {
                provider,
                options,
                commands: command_rx,
                events: event_tx,
            });
            let _ = start.try_send(());
            Box::pin(async move {
                if let Some(hold) = hold {
                    let _ = hold.recv().await;
                }
                Ok(SessionHandle {
                    provider,
                    commands,
                    events,
                    started_anew: false,
                })
            })
        }))
    }

    pub(super) fn hold(&self) {
        *self.held.lock().unwrap() = Some(Vec::new());
    }

    pub(super) fn let_go(&self) {
        self.held.lock().unwrap().take();
    }

    pub(super) fn let_go_of(&self, n: usize) {
        if let Some(gate) = self
            .held
            .lock()
            .unwrap()
            .as_mut()
            .and_then(|gates| gates.get_mut(n))
        {
            gate.take();
        }
    }

    pub(super) fn refuse_in(&self, cwd: &Path, error: String) {
        self.refused
            .lock()
            .unwrap()
            .push((cwd.to_path_buf(), error));
    }

    pub(super) fn load_models(&self, loaded: bool) {
        self.without_models
            .store(!loaded, std::sync::atomic::Ordering::Relaxed);
    }

    pub(super) fn count(&self) -> usize {
        self.started.lock().unwrap().len()
    }

    pub(super) fn started(&self, cx: &mut TestAppContext, n: usize) -> Played {
        while self.count() <= n {
            cx.run_until_recv(&self.starts);
        }
        self.started.lock().unwrap()[n].clone()
    }

    pub(super) fn started_in(&self, cx: &mut TestAppContext, cwd: &Path) -> Played {
        loop {
            if let Some(played) = self
                .started
                .lock()
                .unwrap()
                .iter()
                .find(|played| played.options.cwd == cwd)
            {
                return played.clone();
            }
            cx.run_until_recv(&self.starts);
        }
    }
}

impl Played {
    pub(super) fn next_command(&self, cx: &mut TestAppContext) -> SessionCommand {
        cx.run_until_command(&self.commands)
    }

    pub(super) fn next_steer(&self, cx: &mut TestAppContext) -> String {
        extract!(self.next_command(cx), SessionCommand::Steer { text, .. } => text)
    }

    pub(super) fn next_turn(&self, cx: &mut TestAppContext) -> (u64, String) {
        extract!(self.next_command(cx), SessionCommand::SendTurn { delivery_id, text, .. } => (delivery_id, text))
    }

    pub(super) fn play(&self, events: impl IntoIterator<Item = AgentEvent>) {
        for event in events {
            self.events
                .try_send(event)
                .expect("the host holds the provider's events");
        }
    }

    pub(super) fn end_stream(&self) {
        self.events.close();
    }

    pub(super) fn fence(&self, cx: &mut TestAppContext, id: &str) {
        static FENCES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let mark = format!(
            "fence-{}",
            FENCES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        self.play([AgentEvent::ProviderCommands {
            commands: vec![agent::ProviderCommand {
                name: mark.clone(),
                description: None,
                kind: agent::ProviderCommandKind::Command,
                inline: false,
            }],
        }]);
        cx.run_until_seen(|view| {
            view.status(id)
                .provider_commands
                .iter()
                .any(|command| command.name == mark)
        });
    }

    pub(super) fn start_turn(&self, cx: &mut TestAppContext, turn_id: &str) -> u64 {
        let (delivery_id, _) = self.next_turn(cx);
        self.play([
            AgentEvent::TurnAccepted { delivery_id },
            AgentEvent::TurnStarted {
                turn_id: turn_id.into(),
            },
        ]);
        delivery_id
    }
}

impl Played {
    pub(super) fn control(
        &self,
        cx: &mut TestAppContext,
        tool: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let answered =
            McpClient::connect_server(&self.options, agent::McpRegistration::SERVER_NAME_CONTROL)
                .call_async(tool, arguments);
        let reply = cx.run_until_recv(&answered);
        parse_mcp_reply(&reply)
    }

    pub(super) fn next_worktree_answer(
        &self,
        cx: &mut TestAppContext,
    ) -> (String, agent::WorktreeAnswer) {
        loop {
            if let SessionCommand::RespondWorktree { request_id, answer } = self.next_command(cx) {
                return (request_id, answer);
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct McpClient(pub(crate) agent::McpRegistration, pub(crate) Option<String>);

fn initialize(reg: &agent::McpRegistration) -> (serde_json::Value, Option<String>) {
    rpc(
        &reg.url,
        &reg.bearer_token,
        None,
        serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test-harness","version":"1"}}}),
    )
}

impl McpClient {
    pub(crate) fn connect(reg: &agent::McpRegistration) -> Self {
        let (_, session) = initialize(reg);
        rpc(
            &reg.url,
            &reg.bearer_token,
            session.as_deref(),
            serde_json::json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        );
        Self(reg.clone(), session)
    }

    pub(crate) fn connect_server(options: &agent::SessionOptions, server: &str) -> Self {
        Self::connect(
            options
                .mcp_servers
                .iter()
                .find(|s| s.name == server)
                .unwrap_or_else(|| panic!("missing MCP server {server}")),
        )
    }

    pub(crate) fn without_session(&self) -> Self {
        Self(self.0.clone(), None)
    }

    pub(crate) fn rpc(&self, body: serde_json::Value) -> serde_json::Value {
        rpc(&self.0.url, &self.0.bearer_token, self.1.as_deref(), body).0
    }

    pub(crate) fn instructions(&self) -> Option<String> {
        initialize(&self.0).0["result"]["instructions"]
            .as_str()
            .map(str::to_owned)
    }

    pub(crate) fn listed(&self) -> Vec<String> {
        let listed = self.rpc(serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
        let mut names: Vec<String> = listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    }

    pub(crate) fn call(
        &self,
        tool: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        parse_mcp_reply(&self.rpc(serde_json::json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":tool,"arguments":arguments}})))
    }

    pub(crate) fn call_async(
        &self,
        tool: &str,
        arguments: serde_json::Value,
    ) -> smol::channel::Receiver<serde_json::Value> {
        let (answer, answered) = smol::channel::bounded(1);
        let (client, tool) = (self.clone(), tool.to_owned());
        std::thread::spawn(move || {
            let reply = client.rpc(serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":tool,"arguments":arguments}}));
            if !reply.is_null() {
                let _ = answer.send_blocking(reply);
            }
        });
        answered
    }

    pub(crate) fn cancel(&self) {
        self.rpc(serde_json::json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":2}}));
    }
}

pub(crate) fn parse_mcp_reply(reply: &serde_json::Value) -> Result<serde_json::Value, String> {
    if let Some(error) = reply.get("error") {
        return Err(error["message"].as_str().unwrap_or_default().to_owned());
    }
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    if reply["result"]["isError"] == true {
        Err(text)
    } else {
        Ok(serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text)))
    }
}

pub(super) fn controlled_host(
    cx: &mut TestAppContext,
    store: &SessionStore,
) -> (TestEntity, Providers) {
    let mut server = mcp_host::Host::bind().unwrap();
    let control = control_mcp::start(&mut server);
    let plugins = crate::app::mount_all(&mut server);
    server.start().unwrap();
    let providers = Providers::default();
    let mut state = TestClientState::new(store.clone());
    state.set_provider_launcher(providers.launcher());
    state.attach_control_mcp(control);
    state.attach_tcode_plugins(plugins);
    let state = cx.new_entity(state);
    state.update(cx, |state, cx| {
        state.pump_control_requests(cx);
        state.start(cx);
        state.resume_undelivered_reports(cx);
        state.continue_on_restart(cx);
        state.resume_scheduled_wakes(cx);
        state.start_activity(cx);
    });
    (state, providers)
}

pub(super) fn first_turn(
    state: &TestEntity,
    cx: &mut TestAppContext,
    providers: &Providers,
    id: &str,
    n: usize,
) -> Played {
    state.open(cx, id);
    state.send(cx, id, "Go");
    let provider = providers.started(cx, n);
    provider.start_turn(cx, "turn");
    cx.run_until_seen(|view| view.status(id).running_turn.is_some());
    provider
}

pub(super) fn played_host(
    cx: &mut TestAppContext,
    store: &SessionStore,
) -> (TestEntity, Providers) {
    let providers = Providers::default();
    let mut state = TestClientState::new(store.clone());
    state.set_provider_launcher(providers.launcher());
    let state = cx.new_entity(state);
    state.update(cx, |state, cx| {
        state.start(cx);
        state.resume_undelivered_reports(cx);
        state.continue_on_restart(cx);
        state.resume_scheduled_wakes(cx);
        state.start_activity(cx);
    });
    (state, providers)
}

pub(super) fn stored_thread(
    store: &SessionStore,
    id: &str,
    provider: ProviderKind,
    cwd: &Path,
    edit: impl FnOnce(&mut SessionMeta),
) -> SessionMeta {
    std::fs::create_dir_all(cwd).unwrap();
    let mut meta = SessionMeta::new(provider, cwd.to_path_buf(), None);
    meta.id = id.into();
    edit(&mut meta);
    store.upsert_meta(&meta).unwrap();
    meta
}

pub(super) fn model_spec(id: &str, name: &str, is_default: bool) -> agent::ModelSpec {
    agent::ModelSpec {
        id: id.into(),
        display_name: name.into(),
        is_default,
        options: Vec::new(),
        hears: false,
    }
}

pub(crate) fn rpc(
    url: &str,
    token: &str,
    session: Option<&str>,
    mut body: serde_json::Value,
) -> (serde_json::Value, Option<String>) {
    let mut request = ureq::post(url)
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json")
        .config()
        .proxy(None)
        .build();
    if let Some(session) = session {
        request = request
            .header("Mcp-Session-Id", session)
            .header("MCP-Protocol-Version", "2025-11-25");
    } else if body["method"] != "initialize" {
        body["params"]["_meta"] = serde_json::json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        request = request
            .header("MCP-Protocol-Version", "2026-07-28")
            .header("Mcp-Method", body["method"].as_str().unwrap());
        if let Some(name) = body["params"]["name"].as_str() {
            request = request.header("Mcp-Name", name);
        }
    }
    let mut response = request.send(serde_json::to_vec(&body).unwrap()).unwrap();
    let session = response
        .headers()
        .get("Mcp-Session-Id")
        .and_then(|session| session.to_str().ok())
        .map(str::to_owned);
    let text = response.body_mut().read_to_string().unwrap();
    let json = text
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .find(|data| !data.trim().is_empty())
        .unwrap_or(&text);
    (
        if json.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_str(json).unwrap()
        },
        session,
    )
}

pub(crate) fn next_command(
    commands: &smol::channel::Receiver<SessionCommand>,
) -> Result<SessionCommand, smol::channel::TryRecvError> {
    loop {
        match commands.try_recv() {
            Ok(SessionCommand::ReadAccountUsage { reply }) => answer_usage_read(reply),
            other => return other,
        }
    }
}

pub(crate) fn next_command_blocking(
    commands: &smol::channel::Receiver<SessionCommand>,
) -> Result<SessionCommand, smol::channel::RecvError> {
    loop {
        match commands.recv_blocking() {
            Ok(SessionCommand::ReadAccountUsage { reply }) => answer_usage_read(reply),
            other => return other,
        }
    }
}

fn answer_usage_read(reply: smol::channel::Sender<Result<serde_json::Value, String>>) {
    let _ = reply.try_send(Err("the scripted provider has no account".into()));
}

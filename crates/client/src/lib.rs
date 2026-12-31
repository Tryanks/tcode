pub mod attachment;
pub mod heartbeat;
pub mod host;
pub mod machines;
pub mod original;
pub mod outbox;
pub use original::OriginalTransfer;
pub mod outgoing;
pub mod page;
pub mod pairing;
pub mod recovery;
pub mod speech;
pub mod words;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tcode_core::settings::ProfileSettingsPatch;
use tcode_protocol::{
    ClientMessage, ClientPayload, Command, CommandResponse, EventEnvelope, HostMessage,
    ProtocolError, Query, QueryResponse, Subscription, Topic, encode_line,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    Connected {
        path: Option<tcode_protocol::PathInfo>,
    },
    Syncing {
        path: Option<tcode_protocol::PathInfo>,
    },
    Reconnecting {
        attempt: u32,
        reason: Option<ConnectionFailure>,
    },
    Offline {
        reason: ConnectionFailure,
    },
}

impl ConnectionState {
    pub fn is_connected(&self) -> bool {
        matches!(self, Self::Connected { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionFailure {
    Unreachable(Option<String>),
    Timeout,
    AuthenticationRejected,
    ProtocolMismatch(Option<Box<tcode_protocol::BuildVersion>>),
    HostClosed,
    AccessClosed,
}

impl ConnectionFailure {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::AuthenticationRejected | Self::ProtocolMismatch(_)
        )
    }

    pub fn hello_rejected(
        reason: Option<&str>,
        version: Option<tcode_protocol::BuildVersion>,
    ) -> Self {
        match reason {
            Some("token") => Self::AuthenticationRejected,
            Some("protocol") => Self::ProtocolMismatch(version.map(Box::new)),
            reason => Self::Unreachable(reason.map(str::to_owned)),
        }
    }
}

struct SubscriptionRequest {
    id: u64,
    after: Option<u64>,
    consumed: bool,
}

struct Pending {
    sender: async_channel::Sender<HostMessage>,
    query: bool,
    retained: bool,
}

struct Write {
    id: u64,
    entry: outbox::Entry,
    sent: bool,
    adopted: bool,
    durable: bool,
    stored_bytes: usize,
    wire_bytes: usize,
}

impl Write {
    fn new(id: u64, entry: outbox::Entry, durable: bool) -> Result<Self, ProtocolError> {
        let wire_bytes = encode_line(&ClientMessage {
            principal: None,
            id,
            key: Some(entry.key.clone()),
            payload: ClientPayload::Command(entry.command.clone()),
            group: entry.group.clone(),
            reach: None,
        })?
        .len();
        let stored_bytes = if entry.command.contains_secret() {
            0
        } else {
            serde_json::to_vec(&entry)
                .map_err(outbox::storage_error)?
                .len()
        };
        Ok(Self {
            id,
            entry,
            sent: false,
            adopted: false,
            durable,
            stored_bytes,
            wire_bytes,
        })
    }
}

#[derive(Default)]
struct Delivery {
    writes: VecDeque<Write>,
    storage: Option<Arc<dyn outbox::Storage>>,
    dirty: bool,
    failed: VecDeque<(outbox::Entry, ProtocolError)>,
    acknowledged: VecDeque<outbox::Entry>,
}

enum OriginalRoute {
    Local(Option<Arc<dyn original::OriginalOpener>>),
    Remote(Option<Arc<dyn original::OriginalOpener>>),
}

struct HostLinkInner {
    originals: OriginalRoute,
    transfer_questions: Mutex<Option<async_channel::Sender<original::TransferQuestion>>>,
    to_host: outgoing::Outgoing,
    from_host: async_channel::Receiver<String>,
    pending: Mutex<HashMap<u64, Pending>>,
    unanswered: Mutex<Vec<u64>>,
    delivery: Mutex<Delivery>,
    events_tx: async_channel::Sender<EventEnvelope>,
    events_rx: async_channel::Receiver<EventEnvelope>,
    delivery_changes: (async_channel::Sender<()>, async_channel::Receiver<()>),
    pump_work: (async_channel::Sender<()>, async_channel::Receiver<()>),
    next_id: AtomicU64,
    subscription_transition: Mutex<()>,
    subscribed_topics: Mutex<HashMap<Topic, Subscription>>,
    subscription_requests: Mutex<HashMap<Topic, SubscriptionRequest>>,
    connection_state: Mutex<ConnectionState>,
    group: Mutex<Option<String>>,
    connection_state_tx: async_channel::Sender<ConnectionState>,
    connection_state_rx: async_channel::Receiver<ConnectionState>,
    speech: speech::host::Routes,
}

#[derive(Clone)]
pub struct HostLink {
    inner: Arc<HostLinkInner>,
}

struct PendingRequest {
    link: HostLink,
    id: u64,
}

impl Drop for PendingRequest {
    fn drop(&mut self) {
        self.link.inner.pending.lock().unwrap().remove(&self.id);
    }
}

impl HostLink {
    pub fn new(
        to_host: impl Into<outgoing::Outgoing>,
        from_host: async_channel::Receiver<String>,
    ) -> Self {
        let (events_tx, events_rx) = async_channel::unbounded();
        let (connection_state_tx, connection_state_rx) = async_channel::unbounded();
        let to_host: outgoing::Outgoing = to_host.into();
        let pump_work = async_channel::bounded(1);
        to_host.on_space(pump_work.0.clone());
        Self {
            inner: Arc::new(HostLinkInner {
                originals: OriginalRoute::Local(None),
                transfer_questions: Mutex::new(None),
                to_host,
                from_host,
                pending: Mutex::new(HashMap::new()),
                unanswered: Mutex::new(Vec::new()),
                delivery: Mutex::new(Delivery::default()),
                events_tx,
                events_rx,
                delivery_changes: async_channel::bounded(1),
                pump_work,
                next_id: AtomicU64::new(1),
                subscription_transition: Mutex::new(()),
                subscribed_topics: Mutex::new(HashMap::new()),
                subscription_requests: Mutex::new(HashMap::new()),
                connection_state: Mutex::new(ConnectionState::Connected { path: None }),
                group: Mutex::new(None),
                connection_state_tx,
                connection_state_rx,
                speech: Default::default(),
            }),
        }
    }

    pub fn new_local(
        to_host: impl Into<outgoing::Outgoing>,
        from_host: async_channel::Receiver<String>,
        originals: Option<Arc<dyn original::OriginalOpener>>,
    ) -> Self {
        let mut link = Self::new(to_host, from_host);
        Arc::get_mut(&mut link.inner).unwrap().originals = OriginalRoute::Local(originals);
        link
    }

    pub fn set_group(&self, group: Option<String>) {
        *self.inner.group.lock().unwrap() = group;
    }

    fn group(&self) -> Option<String> {
        self.inner.group.lock().unwrap().clone()
    }

    pub fn is_remote(&self) -> bool {
        matches!(self.inner.originals, OriginalRoute::Remote(_))
    }

    pub fn new_remote(
        to_host: impl Into<outgoing::Outgoing>,
        from_host: async_channel::Receiver<String>,
        originals: Option<Arc<dyn original::OriginalOpener>>,
    ) -> Self {
        let mut link = Self::new(to_host, from_host);
        Arc::get_mut(&mut link.inner).unwrap().originals = OriginalRoute::Remote(originals);
        link
    }

    pub fn read_original(&self, target: tcode_protocol::OriginalTarget) -> OriginalTransfer {
        let opener: Arc<dyn original::OriginalOpener> = match &self.inner.originals {
            OriginalRoute::Local(None) => Arc::new(original::LocalOriginal(self.clone())),
            OriginalRoute::Local(Some(opener)) => opener.clone(),
            OriginalRoute::Remote(Some(opener)) => opener.clone(),
            OriginalRoute::Remote(None) => Arc::new(original::UnsupportedOriginal),
        };
        OriginalTransfer::new(
            opener,
            self.inner.transfer_questions.lock().unwrap().clone(),
            target,
        )
    }

    pub fn transfer_questions(&self) -> async_channel::Receiver<original::TransferQuestion> {
        let (questions, asked) = async_channel::unbounded();
        *self.inner.transfer_questions.lock().unwrap() = Some(questions);
        asked
    }

    pub async fn pump(&self) {
        enum Input {
            Line(Result<String, async_channel::RecvError>),
            Work,
        }
        loop {
            self.save_outbox();
            let input = futures_lite::future::race(
                async { Input::Line(self.inner.from_host.recv().await) },
                async {
                    match self.inner.pump_work.1.recv().await {
                        Ok(()) => Input::Work,
                        Err(_) => std::future::pending().await,
                    }
                },
            )
            .await;
            let line = match input {
                Input::Line(Ok(line)) => line,
                Input::Line(Err(_)) => break,
                Input::Work => {
                    self.settle_unanswered().await;
                    self.flush_outbox();
                    continue;
                }
            };
            self.handle_line(line).await;
        }
        self.save_outbox();
        self.inner.pending.lock().unwrap().clear();
        self.inner.events_tx.close();
    }

    async fn settle_unanswered(&self) {
        let unanswered = std::mem::take(&mut *self.inner.unanswered.lock().unwrap());
        if unanswered.is_empty() {
            return;
        }
        while let Ok(line) = self.inner.from_host.try_recv() {
            self.handle_line(line).await;
        }
        for id in unanswered {
            let Some(waiter) = self.inner.pending.lock().unwrap().remove(&id) else {
                continue;
            };
            let _ = waiter.sender.try_send(if waiter.query {
                HostMessage::QueryResult {
                    id,
                    result: Err(error(
                        "disconnected",
                        "Connection lost; retry this read after syncing",
                    )),
                }
            } else {
                HostMessage::Ack {
                    id,
                    result: Err(error(
                        "disconnected",
                        "Connection lost before acknowledgement",
                    )),
                }
            });
        }
    }

    async fn handle_line(&self, line: String) {
        match tcode_protocol::read_host_line(&line) {
            Ok((HostMessage::Event(envelope), set_aside)) => {
                if self
                    .inner
                    .subscribed_topics
                    .lock()
                    .unwrap()
                    .contains_key(&envelope.topic)
                    && !self.inner.speech.take(&envelope)
                {
                    let partly = (!set_aside.is_empty()).then(|| EventEnvelope {
                        request_id: None,
                        topic: envelope.topic.clone(),
                        event: tcode_protocol::ServerEvent::Unreadable(ProtocolError::new(
                            ProtocolError::PARTLY_UNREADABLE,
                            set_aside.join(", "),
                        )),
                    });
                    let _ = self.inner.events_tx.send(envelope).await;
                    if let Some(partly) = partly {
                        let _ = self.inner.events_tx.send(partly).await;
                    }
                }
            }
            Ok((HostMessage::Resubscribe, _)) => {
                let _transition = self.inner.subscription_transition.lock().unwrap();
                self.send_subscriptions_again();
            }
            Ok((
                message @ (HostMessage::Ack { id, .. } | HostMessage::QueryResult { id, .. }),
                _,
            )) => {
                if matches!(message, HostMessage::Ack { .. }) {
                    let mut delivery = self.inner.delivery.lock().unwrap();
                    if let Some(index) = delivery.writes.iter().position(|write| write.id == id) {
                        let write = delivery.writes.remove(index).unwrap();
                        if let HostMessage::Ack {
                            result: Err(error), ..
                        } = &message
                        {
                            delivery
                                .failed
                                .push_back((write.entry.clone(), error.clone()));
                            while delivery.failed.len() > outbox::MAX_ITEMS {
                                delivery.failed.pop_front();
                            }
                        }
                        if let HostMessage::Ack { result: Ok(_), .. } = &message
                            && !write.adopted
                            && (write.entry.command.carries_message()
                                || matches!(
                                    write.entry.command,
                                    Command::UpdateProfileSettings { .. }
                                ))
                        {
                            delivery.acknowledged.push_back(write.entry);
                            while delivery.acknowledged.len() > outbox::MAX_ITEMS
                                || serde_json::to_vec(&delivery.acknowledged)
                                    .map_or(true, |bytes| bytes.len() > outbox::MAX_BYTES)
                            {
                                delivery.acknowledged.pop_front();
                            }
                        }
                        delivery.dirty |= delivery.storage.is_some() && write.stored_bytes > 0;
                        let _ = self.inner.delivery_changes.0.try_send(());
                    }
                }
                if let Some(waiter) = self.inner.pending.lock().unwrap().remove(&id) {
                    let _ = waiter.sender.try_send(message);
                }
                self.flush_outbox();
            }
            Err(error) => log::error!("failed to decode host message: {}", error.message),
        }
    }

    fn save_outbox(&self) {
        let (storage, entries, saving) = {
            let mut delivery = self.inner.delivery.lock().unwrap();
            let saving: Vec<u64> = delivery
                .writes
                .iter()
                .filter(|write| !write.durable)
                .map(|write| write.id)
                .collect();
            let Some(storage) = delivery.storage.clone() else {
                return;
            };
            if saving.is_empty() && !(delivery.dirty && self.inner.from_host.is_empty()) {
                return;
            }
            delivery.dirty = false;
            (storage, snapshot(&delivery), saving)
        };
        let result = storage.save(&entries);
        let mut delivery = self.inner.delivery.lock().unwrap();
        let mut failed = Vec::new();
        match result {
            Ok(()) => {
                for write in &mut delivery.writes {
                    write.durable |= saving.contains(&write.id);
                }
            }
            Err(error) => {
                log::error!("could not save the outbox: {}", error.message);
                let mut index = 0;
                while index < delivery.writes.len() {
                    if saving.contains(&delivery.writes[index].id) {
                        let write = delivery.writes.remove(index).unwrap();
                        delivery.failed.push_back((write.entry, error.clone()));
                        failed.push((write.id, error.clone()));
                    } else {
                        index += 1;
                    }
                }
                while delivery.failed.len() > outbox::MAX_ITEMS {
                    delivery.failed.pop_front();
                }
            }
        }
        drop(delivery);
        for (id, error) in failed {
            if let Some(waiter) = self.inner.pending.lock().unwrap().remove(&id) {
                let _ = waiter.sender.try_send(HostMessage::Ack {
                    id,
                    result: Err(error),
                });
            }
        }
        let _ = self.inner.delivery_changes.0.try_send(());
        self.flush_outbox();
    }

    pub fn restore_outbox(
        &self,
        storage: Arc<dyn outbox::Storage>,
    ) -> Result<usize, ProtocolError> {
        let restored = storage.load()?;
        if !restored.unreadable.is_empty() {
            storage.set_aside(&restored.unreadable)?;
            storage.save(&restored.entries)?;
        }
        let mut delivery = self.inner.delivery.lock().unwrap();
        delivery.storage = Some(storage);
        for entry in restored.entries {
            let write = Write::new(self.next_id(), entry, true)?;
            delivery.writes.push_back(write);
        }
        Ok(restored.unreadable.len())
    }

    pub fn pending_commands(&self) -> Vec<(String, Command)> {
        self.inner
            .delivery
            .lock()
            .unwrap()
            .writes
            .iter()
            .map(|write| (write.entry.key.clone(), write.entry.command.clone()))
            .collect()
    }

    pub fn delivery_changes(&self) -> async_channel::Receiver<()> {
        self.inner.delivery_changes.1.clone()
    }

    pub fn profile_edits_under_way(&self) -> Vec<(String, ProfileSettingsPatch)> {
        let delivery = self.inner.delivery.lock().unwrap();
        delivery
            .acknowledged
            .iter()
            .chain(delivery.writes.iter().map(|write| &write.entry))
            .filter_map(|entry| match &entry.command {
                Command::UpdateProfileSettings { profile_id, patch } => {
                    Some((profile_id.clone(), patch.clone()))
                }
                _ => None,
            })
            .collect()
    }

    pub fn retire_acknowledged_profile_edits(&self) {
        self.inner
            .delivery
            .lock()
            .unwrap()
            .acknowledged
            .retain(|entry| !matches!(entry.command, Command::UpdateProfileSettings { .. }));
    }

    pub fn acknowledged_commands(&self) -> Vec<outbox::Entry> {
        self.inner
            .delivery
            .lock()
            .unwrap()
            .acknowledged
            .iter()
            .cloned()
            .collect()
    }

    pub fn retire_acknowledged_message(&self, key: &str) {
        let mut delivery = self.inner.delivery.lock().unwrap();
        delivery.acknowledged.retain(|entry| entry.key != key);
        for write in &mut delivery.writes {
            if write.entry.key == key {
                write.adopted = true;
            }
        }
    }

    pub fn failed_commands(&self) -> Vec<(outbox::Entry, ProtocolError)> {
        self.inner
            .delivery
            .lock()
            .unwrap()
            .failed
            .iter()
            .cloned()
            .collect()
    }

    pub fn discard_failed(&self, key: &str) {
        self.inner
            .delivery
            .lock()
            .unwrap()
            .failed
            .retain(|(entry, _)| entry.key != key);
        let _ = self.inner.delivery_changes.0.try_send(());
    }

    pub fn retry_failed(&self, key: &str) -> Result<(), ProtocolError> {
        let entry = self
            .inner
            .delivery
            .lock()
            .unwrap()
            .failed
            .iter()
            .find(|(entry, _)| entry.key == key)
            .map(|(entry, _)| entry.clone());
        if let Some(entry) = entry {
            self.enqueue(self.next_id(), entry.command, entry.group)?;
            self.discard_failed(key);
        }
        Ok(())
    }

    fn retry_messages_refused_for_an_unloaded_thread(&self) {
        let keys: Vec<String> = self
            .inner
            .delivery
            .lock()
            .unwrap()
            .failed
            .iter()
            .filter(|(entry, error)| {
                entry.command.carries_message() && error.code == ProtocolError::UNKNOWN_SESSION
            })
            .map(|(entry, _)| entry.key.clone())
            .collect();
        for key in keys {
            let _ = self.retry_failed(&key);
        }
    }

    fn enqueue(
        &self,
        id: u64,
        command: Command,
        group: Option<String>,
    ) -> Result<(), ProtocolError> {
        let state = command
            .contains_secret()
            .then(|| self.inner.connection_state.lock().unwrap());
        if state.as_ref().is_some_and(|state| !is_live_state(state)) {
            return Err(error(
                "disconnected",
                "Saving a secret requires a connection",
            ));
        }
        let entry = outbox::Entry {
            key: uuid::Uuid::new_v4().to_string(),
            command,
            group,
        };
        let mut write = Write::new(id, entry, true)?;
        let mut delivery = self.inner.delivery.lock().unwrap();
        let saved = delivery.storage.is_some() && write.stored_bytes > 0;
        write.durable = !saved;
        delivery.writes.push_back(write);
        let mut evicted = Vec::new();
        while delivery.writes.len() > outbox::MAX_ITEMS
            || outbox_bytes(&delivery) > outbox::MAX_BYTES
        {
            evicted.push(delivery.writes.pop_front().unwrap());
        }
        if saved || evicted.iter().any(|write| write.stored_bytes > 0) {
            delivery.dirty |= delivery.storage.is_some();
            let _ = self.inner.pump_work.0.try_send(());
        }
        for write in &evicted {
            delivery.failed.push_back((
                write.entry.clone(),
                outbox_full_error("The oldest pending write exceeded the outbox limit"),
            ));
        }
        while delivery.failed.len() > outbox::MAX_ITEMS {
            delivery.failed.pop_front();
        }
        drop(delivery);
        drop(state);
        let _ = self.inner.delivery_changes.0.try_send(());
        let mut rejected = false;
        for write in evicted {
            rejected |= write.id == id;
            if let Some(waiter) = self.inner.pending.lock().unwrap().remove(&write.id) {
                let _ = waiter.sender.try_send(HostMessage::Ack {
                    id: write.id,
                    result: Err(outbox_full_error(
                        "The oldest pending write exceeded the outbox limit",
                    )),
                });
            }
        }
        self.flush_outbox();
        if rejected {
            Err(outbox_full_error("Write exceeds the outbox byte limit"))
        } else {
            Ok(())
        }
    }

    fn flush_outbox(&self) {
        if !is_live_state(&self.connection_state()) {
            return;
        }
        let mut delivery = self.inner.delivery.lock().unwrap();
        for write in delivery
            .writes
            .iter_mut()
            .skip_while(|write| write.sent)
            .take_while(|write| write.durable)
        {
            let message = ClientMessage {
                principal: None,
                id: write.id,
                key: Some(write.entry.key.clone()),
                payload: ClientPayload::Command(write.entry.command.clone()),
                group: write.entry.group.clone(),
                reach: None,
            };
            let Ok(line) = encode_line(&message) else {
                break;
            };
            if self.inner.to_host.try_send(line).is_err() {
                break;
            }
            write.sent = true;
        }
    }

    fn next_id(&self) -> u64 {
        self.inner.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn send_payload(&self, id: u64, payload: ClientPayload) -> Result<(), ProtocolError> {
        let line = encode_line(&ClientMessage {
            principal: None,
            key: None,
            id,
            payload,
            group: self.group(),
            reach: None,
        })?;
        self.inner
            .to_host
            .try_send(line)
            .map_err(|error| ProtocolError {
                code: if error.is_full() {
                    "queue_full"
                } else {
                    "transport_closed"
                }
                .into(),
                message: if error.is_full() {
                    "QueueFull"
                } else {
                    "transport closed"
                }
                .into(),
            })
    }

    fn begin_request(
        &self,
        id: u64,
        payload: ClientPayload,
    ) -> Result<async_channel::Receiver<HostMessage>, ProtocolError> {
        let (sender, receiver) = async_channel::bounded(1);
        let query = matches!(payload, ClientPayload::Query(_));
        let state_guard = query.then(|| self.inner.connection_state.lock().unwrap());
        if state_guard
            .as_ref()
            .is_some_and(|state| !is_live_state(state))
        {
            return Err(error("disconnected", "Read requires a connection"));
        }
        self.inner.pending.lock().unwrap().insert(
            id,
            Pending {
                sender,
                query,
                retained: matches!(&payload, ClientPayload::Command(command) if command.requires_delivery_key()),
            },
        );
        if let ClientPayload::Command(command) = &payload
            && command.requires_delivery_key()
        {
            if let Err(error) = self.enqueue(id, command.clone(), self.group()) {
                self.inner.pending.lock().unwrap().remove(&id);
                return Err(error);
            }
            return Ok(receiver);
        }
        if let Err(error) = self.send_payload(id, payload) {
            self.inner.pending.lock().unwrap().remove(&id);
            return Err(error);
        }
        Ok(receiver)
    }

    async fn request(&self, payload: ClientPayload) -> Result<HostMessage, ProtocolError> {
        let id = self.next_id();
        let _pending = PendingRequest {
            link: self.clone(),
            id,
        };
        self.begin_request(id, payload)?
            .recv()
            .await
            .map_err(transport_error)
    }

    pub fn dispatch(&self, command: Command) -> Result<(), ProtocolError> {
        let id = self.next_id();
        if command.requires_delivery_key() {
            self.enqueue(id, command, self.group())
        } else {
            self.send_payload(id, ClientPayload::Command(command))
        }
    }

    pub fn command(
        &self,
        command: Command,
    ) -> impl Future<Output = Result<CommandResponse, ProtocolError>> + Send + 'static {
        let id = self.next_id();
        let pending = PendingRequest {
            link: self.clone(),
            id,
        };
        let sent = self.begin_request(id, ClientPayload::Command(command));
        async move {
            let _pending = pending;
            match sent?.recv().await.map_err(transport_error)? {
                HostMessage::Ack { result, .. } => result,
                other => Err(unexpected_response("command ack", &other)),
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn command_blocking(&self, command: Command) -> Result<CommandResponse, ProtocolError> {
        let id = self.next_id();
        match self
            .begin_request(id, ClientPayload::Command(command))?
            .recv_blocking()
            .map_err(transport_error)?
        {
            HostMessage::Ack { result, .. } => result,
            other => Err(unexpected_response("command ack", &other)),
        }
    }

    pub async fn query(&self, query: Query) -> Result<QueryResponse, ProtocolError> {
        match self.request(ClientPayload::Query(query)).await? {
            HostMessage::QueryResult { result, .. } => result,
            other => Err(unexpected_response("query result", &other)),
        }
    }

    pub fn subscribe(&self, subscription: Subscription) -> Result<(), ProtocolError> {
        let _transition = self.inner.subscription_transition.lock().unwrap();
        self.inner
            .subscribed_topics
            .lock()
            .unwrap()
            .insert(subscription.topic.clone(), subscription.clone());
        self.send_subscription(subscription)
    }

    fn send_subscription(&self, subscription: Subscription) -> Result<(), ProtocolError> {
        let id = self.next_id();
        self.inner.subscription_requests.lock().unwrap().insert(
            subscription.topic.clone(),
            SubscriptionRequest {
                id,
                after: subscription.after,
                consumed: false,
            },
        );
        if matches!(
            self.connection_state(),
            ConnectionState::Reconnecting { .. } | ConnectionState::Offline { .. }
        ) {
            return Ok(());
        }
        self.send_payload(id, ClientPayload::Subscribe(subscription))
    }

    pub fn subscription_reply_is_current(&self, envelope: &EventEnvelope) -> bool {
        envelope
            .request_id
            .is_none_or(|id| self.subscription_request_id(&envelope.topic) == Some(id))
    }

    pub fn subscription_request_id(&self, topic: &Topic) -> Option<u64> {
        self.inner
            .subscription_requests
            .lock()
            .unwrap()
            .get(topic)
            .filter(|request| !request.consumed)
            .map(|request| request.id)
    }

    pub fn consume_session_snapshot(
        &self,
        topic: &Topic,
        request_id: Option<u64>,
    ) -> Option<Option<u64>> {
        let id = request_id?;
        let mut requests = self.inner.subscription_requests.lock().unwrap();
        let request = requests.get_mut(topic)?;
        if request.id != id || request.consumed {
            return None;
        }
        request.consumed = true;
        Some(request.after)
    }

    pub fn unsubscribe(&self, subscription: Subscription) -> Result<(), ProtocolError> {
        let _transition = self.inner.subscription_transition.lock().unwrap();
        let removed = self
            .inner
            .subscribed_topics
            .lock()
            .unwrap()
            .remove(&subscription.topic);
        self.inner
            .subscription_requests
            .lock()
            .unwrap()
            .remove(&subscription.topic);
        if removed.is_none() {
            return Ok(());
        }
        let id = self.next_id();
        if matches!(
            self.connection_state(),
            ConnectionState::Reconnecting { .. } | ConnectionState::Offline { .. }
        ) {
            return Ok(());
        }
        self.send_payload(id, ClientPayload::Unsubscribe(subscription))
    }

    pub fn remember_after(&self, topic: &Topic, after: u64) {
        let _transition = self.inner.subscription_transition.lock().unwrap();
        let Some(subscription) = self.advance_after(topic, after) else {
            return;
        };
        let id = self.next_id();
        self.inner.subscription_requests.lock().unwrap().insert(
            subscription.topic.clone(),
            SubscriptionRequest {
                id,
                after: subscription.after,
                consumed: false,
            },
        );
    }

    pub fn remember_known_index(&self, topic: &Topic, fingerprint: Option<String>) {
        let _transition = self.inner.subscription_transition.lock().unwrap();
        if let Some(subscription) = self.inner.subscribed_topics.lock().unwrap().get_mut(topic) {
            subscription.known_index = fingerprint;
        }
    }

    fn advance_after(&self, topic: &Topic, after: u64) -> Option<Subscription> {
        let mut topics = self.inner.subscribed_topics.lock().unwrap();
        let subscription = topics.get_mut(topic)?;
        if subscription.after == Some(after) {
            return None;
        }
        subscription.after = Some(after);
        Some(subscription.clone())
    }

    pub fn subscriptions(&self) -> Vec<Subscription> {
        self.inner
            .subscribed_topics
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect()
    }

    pub fn events(&self) -> async_channel::Receiver<EventEnvelope> {
        self.inner.events_rx.clone()
    }

    pub fn subscribed_topics(&self) -> Vec<Topic> {
        self.inner
            .subscribed_topics
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    }

    pub fn wake(&self, wake: recovery::Wake) {
        self.inner.to_host.wake(wake);
    }

    pub fn connection_state(&self) -> ConnectionState {
        self.inner.connection_state.lock().unwrap().clone()
    }

    pub fn set_connection_state(&self, state: ConnectionState) {
        let _transition = self.inner.subscription_transition.lock().unwrap();
        let mut current = self.inner.connection_state.lock().unwrap();
        let previous = std::mem::replace(&mut *current, state.clone());
        if matches!(
            state,
            ConnectionState::Reconnecting { .. } | ConnectionState::Offline { .. }
        ) {
            self.inner.unanswered.lock().unwrap().extend(
                self.inner
                    .pending
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(_, waiter)| waiter.query || !waiter.retained)
                    .map(|(id, _)| *id),
            );
            let _ = self.inner.pump_work.0.try_send(());
            for write in &mut self.inner.delivery.lock().unwrap().writes {
                write.sent = false;
            }
            for topic in self.inner.speech.disconnected() {
                self.inner.subscribed_topics.lock().unwrap().remove(&topic);
            }
        }
        drop(current);
        let restores_subscriptions = match &state {
            ConnectionState::Syncing { .. } => !matches!(previous, ConnectionState::Syncing { .. }),
            ConnectionState::Connected { .. } => !matches!(
                previous,
                ConnectionState::Syncing { .. } | ConnectionState::Connected { .. }
            ),
            _ => false,
        };
        if restores_subscriptions {
            self.send_subscriptions_again();
            self.retry_messages_refused_for_an_unloaded_thread();
        }
        if matches!(
            state,
            ConnectionState::Syncing { .. } | ConnectionState::Connected { .. }
        ) {
            self.flush_outbox();
        }
        let _ = self.inner.connection_state_tx.try_send(state);
    }

    fn send_subscriptions_again(&self) {
        let mut subscriptions = self.subscriptions();
        subscriptions.sort_by_key(|subscription| subscription.topic != Topic::Scope);
        for subscription in subscriptions {
            let _ = self.send_subscription(subscription);
        }
    }

    pub fn connection_state_changes(&self) -> async_channel::Receiver<ConnectionState> {
        self.inner.connection_state_rx.clone()
    }

    pub fn close(&self) {
        self.inner.to_host.close();
        self.inner.from_host.close();
        self.inner.connection_state_tx.close();
        self.inner.delivery_changes.0.close();
    }

    pub async fn shutdown(&self) -> Result<(), ProtocolError> {
        let result = self.command(Command::ShutdownAllAndFlush).await;
        self.close();
        expect_unit_shutdown(result)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn shutdown_blocking(&self) -> Result<(), ProtocolError> {
        let result = self.command_blocking(Command::ShutdownAllAndFlush);
        self.close();
        expect_unit_shutdown(result)
    }
}

fn is_live_state(state: &ConnectionState) -> bool {
    matches!(
        state,
        ConnectionState::Connected { .. } | ConnectionState::Syncing { .. }
    )
}

fn outbox_full_error(message: &str) -> ProtocolError {
    error("outbox_full", message)
}

fn expect_unit_shutdown(
    result: Result<CommandResponse, ProtocolError>,
) -> Result<(), ProtocolError> {
    match result? {
        CommandResponse::Unit => Ok(()),
        other => Err(ProtocolError {
            code: "unexpected_response".into(),
            message: format!("expected unit shutdown ack, got {other:?}"),
        }),
    }
}

fn unexpected_response(expected: &str, actual: &HostMessage) -> ProtocolError {
    ProtocolError {
        code: "unexpected_response".into(),
        message: format!("expected {expected}, got {actual:?}"),
    }
}

fn transport_error(error: impl std::fmt::Display) -> ProtocolError {
    ProtocolError::new("transport_closed", error.to_string())
}

fn error(code: &str, message: &str) -> ProtocolError {
    ProtocolError::new(code, message)
}

fn snapshot(delivery: &Delivery) -> Vec<outbox::Entry> {
    delivery
        .writes
        .iter()
        .filter(|write| !write.entry.command.contains_secret())
        .map(|write| write.entry.clone())
        .collect()
}

fn outbox_bytes(delivery: &Delivery) -> usize {
    let (stored, entries, wire) = delivery.writes.iter().fold(
        (0_usize, 0_usize, 0_usize),
        |(stored, entries, wire), write| {
            (
                stored.saturating_add(write.stored_bytes),
                entries + usize::from(write.stored_bytes > 0),
                wire.saturating_add(write.wire_bytes),
            )
        },
    );
    stored
        .saturating_add(entries.saturating_sub(1) + 2)
        .max(wire)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tcode_protocol::ServerEvent;

    #[derive(Default)]
    struct MemoryStorage(Mutex<Vec<outbox::Entry>>, std::sync::atomic::AtomicBool);
    impl outbox::Storage for MemoryStorage {
        fn load(&self) -> Result<outbox::Restored, ProtocolError> {
            Ok(outbox::Restored {
                entries: self.0.lock().unwrap().clone(),
                unreadable: Vec::new(),
            })
        }
        fn set_aside(&self, _: &[serde_json::Value]) -> Result<(), ProtocolError> {
            Ok(())
        }
        fn save(&self, entries: &[outbox::Entry]) -> Result<(), ProtocolError> {
            if self.1.load(Ordering::Relaxed) {
                return Err(outbox::storage_error("disk full"));
            }
            *self.0.lock().unwrap() = entries.to_vec();
            Ok(())
        }
    }

    fn cx() -> std::task::Context<'static> {
        std::task::Context::from_waker(std::task::Waker::noop())
    }

    fn unbounded_link() -> (
        HostLink,
        async_channel::Receiver<String>,
        async_channel::Sender<String>,
    ) {
        let (to_host, outgoing) = async_channel::unbounded();
        let (incoming, from_host) = async_channel::unbounded();
        (HostLink::new(to_host, from_host), outgoing, incoming)
    }

    fn stored_link() -> (
        Arc<MemoryStorage>,
        HostLink,
        async_channel::Receiver<String>,
        async_channel::Sender<String>,
    ) {
        let storage = Arc::new(MemoryStorage::default());
        let (link, outgoing, incoming) = unbounded_link();
        link.restore_outbox(storage.clone()).unwrap();
        (storage, link, outgoing, incoming)
    }

    fn set_reconnecting(link: &HostLink) {
        link.set_connection_state(ConnectionState::Reconnecting {
            attempt: 1,
            reason: None,
        });
    }

    fn set_syncing(link: &HostLink) {
        link.set_connection_state(ConnectionState::Syncing { path: None });
    }

    fn poll_pending<F: std::future::Future>(fut: std::pin::Pin<&mut F>) {
        assert!(fut.poll(&mut cx()).is_pending());
    }

    fn poll_ready<F: std::future::Future>(fut: std::pin::Pin<&mut F>) -> F::Output {
        match fut.poll(&mut cx()) {
            std::task::Poll::Ready(out) => out,
            std::task::Poll::Pending => panic!("future unexpectedly pending"),
        }
    }

    fn push_ack<F: std::future::Future>(
        incoming: &async_channel::Sender<String>,
        pump: std::pin::Pin<&mut F>,
        id: u64,
        result: Result<CommandResponse, ProtocolError>,
    ) {
        incoming.try_send(ack(id, result)).unwrap();
        poll_pending(pump);
    }

    #[test]
    fn a_write_is_sent_only_once_saved_and_one_that_cannot_be_saved_fails_unsent() {
        let (storage, link, outgoing, _incoming) = stored_link();
        let mut pump = std::pin::pin!(link.pump());
        poll_pending(pump.as_mut());
        link.dispatch(rename(0)).unwrap();
        assert!(outgoing.try_recv().is_err(), "sent before it was saved");
        poll_pending(pump.as_mut());
        let saved = storage.0.lock().unwrap().clone();
        assert_eq!(saved.len(), 1);
        assert_eq!(
            request(&outgoing).key.as_deref(),
            Some(saved[0].key.as_str())
        );

        storage.1.store(true, Ordering::Relaxed);
        let mut second = std::pin::pin!(link.command(rename(1)));
        poll_pending(second.as_mut());
        poll_pending(pump.as_mut());
        assert_eq!(
            poll_ready(second.as_mut()).unwrap_err().code,
            "outbox_storage"
        );
        assert!(outgoing.try_recv().is_err(), "an unsaved write was sent");
        assert_eq!(pending_titles(&link), ["0"]);
        assert!(matches!(
            &link.failed_commands()[..],
            [(outbox::Entry { command: Command::RenameSession { title, .. }, .. }, _)] if title == "1"
        ));
        link.close();
        poll_ready(pump.as_mut());
    }

    #[test]
    fn secrets_keep_reconnect_delivery_keys_without_entering_the_persisted_outbox() {
        let (storage, link, outgoing, incoming) = stored_link();
        let mut pump = std::pin::pin!(link.pump());
        for command in [
            Command::SetHostToken {
                host: "github.com".into(),
                token: Some("fixture-private-token".into()),
                email: None,
            },
            Command::SetProfileSecret {
                profile_id: "claude".into(),
                name: "KEY".into(),
                value: Some("fixture-private-token".into()),
            },
            Command::CreateThirdPartyProfile {
                provider: serde_json::from_str("\"claude_code\"").unwrap(),
                name: "sample".into(),
                base_url: "https://example.com".into(),
                model: None,
                api_key: "fixture-private-token".into(),
                inherit_config: false,
            },
            Command::SubmitProviderLoginCode {
                profile_id: "claude".into(),
                code: "fixture-private-token".into(),
            },
        ] {
            link.dispatch(command.clone()).unwrap();
            let req = request(&outgoing);
            assert!(req.key.is_some());
            assert_eq!(req.payload, ClientPayload::Command(command));
            assert!(storage.0.lock().unwrap().is_empty());
            set_reconnecting(&link);
            set_syncing(&link);
            let replay = request(&outgoing);
            assert_eq!(replay.key, req.key);
            assert_eq!(replay.payload, req.payload);
            push_ack(
                &incoming,
                pump.as_mut(),
                replay.id,
                Ok(CommandResponse::Unit),
            );
            assert!(link.pending_commands().is_empty());
            assert!(storage.0.lock().unwrap().is_empty());
        }
        set_reconnecting(&link);
        assert!(
            link.dispatch(Command::SetHostToken {
                host: "github.com".into(),
                token: Some("fixture-private-token".into()),
                email: None,
            })
            .is_err()
        );
        assert!(storage.0.lock().unwrap().is_empty());
        link.close();
        poll_ready(pump.as_mut());
    }

    #[test]
    fn terminal_input_while_offline_keeps_pending_messages_and_saves_nothing() {
        let storage = Arc::new(MemoryStorage::default());
        let (to_host, _transport) = outgoing::channel();
        let (_incoming, from_host) = async_channel::unbounded();
        let link = HostLink::new(to_host, from_host);
        link.restore_outbox(storage.clone()).unwrap();
        set_reconnecting(&link);
        let mut pump = std::pin::pin!(link.pump());
        link.dispatch(rename(0)).unwrap();
        for _ in 0..outbox::MAX_ITEMS {
            let _ = link.dispatch(Command::TerminalInput {
                terminal_id: 1,
                bytes: b"x".to_vec(),
            });
            let _ = link.dispatch(Command::SetTerminalHeight {
                session_id: "one".into(),
                height: 240.,
            });
        }
        poll_pending(pump.as_mut());
        assert_eq!(pending_titles(&link), ["0"]);
        assert!(link.failed_commands().is_empty());
        let saved = storage.0.lock().unwrap().clone();
        assert!(matches!(
            &saved[..],
            [outbox::Entry {
                command: Command::RenameSession { .. },
                ..
            }]
        ));
        link.close();
        poll_ready(pump.as_mut());
    }

    #[test]
    fn durable_writes_recreate_in_order_and_oldest_surplus_fails() {
        let (storage, link, _outgoing, _incoming) = stored_link();
        set_reconnecting(&link);
        let mut first = std::pin::pin!(link.command(rename(0)));
        poll_pending(first.as_mut());
        for i in 1..=256 {
            link.dispatch(rename(i)).unwrap();
        }
        assert_eq!(poll_ready(first.as_mut()).unwrap_err().code, "outbox_full");
        let mut saving = std::pin::pin!(link.pump());
        poll_pending(saving.as_mut());
        let entries = storage.0.lock().unwrap().clone();
        assert_eq!(entries.len(), 256);
        link.close();
        poll_ready(saving.as_mut());
        let (recreated, outgoing, incoming) = unbounded_link();
        recreated.restore_outbox(storage.clone()).unwrap();
        set_syncing(&recreated);
        let mut pump = std::pin::pin!(recreated.pump());
        let requests: Vec<_> = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let req = request(&outgoing);
                assert_eq!(req.key.as_deref(), Some(entry.key.as_str()));
                assert!(matches!(
                    &req.payload,
                    ClientPayload::Command(Command::RenameSession { title, .. })
                        if *title == (index + 1).to_string()
                ));
                req
            })
            .collect();
        assert!(outgoing.try_recv().is_err());
        for (index, req) in requests.iter().enumerate() {
            push_ack(&incoming, pump.as_mut(), req.id, Ok(CommandResponse::Unit));
            assert_eq!(storage.0.lock().unwrap().len(), entries.len() - index - 1);
        }
        assert!(recreated.pending_commands().is_empty());
        recreated.close();
        poll_ready(pump.as_mut());
    }

    fn rename(title: usize) -> Command {
        Command::RenameSession {
            session_id: "one".into(),
            title: title.to_string(),
        }
    }

    fn message(text: &str) -> Command {
        Command::SendTurn {
            session_id: "one".into(),
            text: text.into(),
            attachment_paths: Vec::new(),
        }
    }

    fn request(outgoing: &async_channel::Receiver<String>) -> ClientMessage {
        tcode_protocol::decode_client_line(&outgoing.try_recv().unwrap()).unwrap()
    }

    fn ack(id: u64, result: Result<CommandResponse, ProtocolError>) -> String {
        encode_line(&HostMessage::Ack { id, result }).unwrap()
    }

    fn pending_titles(link: &HostLink) -> Vec<String> {
        link.pending_commands()
            .into_iter()
            .map(|(_, command)| match command {
                Command::RenameSession { title, .. } => title,
                other => panic!("unexpected {other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_write_keeps_the_group_it_was_made_in_and_a_read_asks_for_the_selected_one() {
        let (storage, link, _outgoing, _incoming) = stored_link();
        set_reconnecting(&link);
        link.set_group(Some("home".into()));
        link.dispatch(message("in home")).unwrap();
        link.set_group(Some("work".into()));
        link.dispatch(message("in work")).unwrap();
        let mut saving = std::pin::pin!(link.pump());
        poll_pending(saving.as_mut());
        link.close();
        poll_ready(saving.as_mut());

        let (reopened, outgoing, incoming) = unbounded_link();
        reopened.restore_outbox(storage).unwrap();
        reopened.set_group(Some("work".into()));
        set_syncing(&reopened);
        let mut pump = std::pin::pin!(reopened.pump());
        let sent = [request(&outgoing), request(&outgoing)];
        assert_eq!(
            sent.each_ref().map(|sent| sent.group.as_deref()),
            [Some("home"), Some("work")]
        );
        push_ack(
            &incoming,
            pump.as_mut(),
            sent[0].id,
            Err(error("rejected", "no")),
        );
        let refused = reopened.failed_commands().remove(0).0.key;
        reopened.retry_failed(&refused).unwrap();
        poll_pending(pump.as_mut());
        assert_eq!(request(&outgoing).group.as_deref(), Some("home"));

        let mut query = std::pin::pin!(reopened.query(Query::Ping));
        poll_pending(query.as_mut());
        assert_eq!(request(&outgoing).group.as_deref(), Some("work"));
        reopened.close();
        poll_ready(pump.as_mut());
    }

    #[test]
    fn retained_writes_are_pipelined_and_acks_clear_them_wherever_they_sit() {
        let (link, outgoing, incoming) = unbounded_link();
        let mut pump = std::pin::pin!(link.pump());
        let mut futures: Vec<_> = (0..3)
            .map(|title| Box::pin(link.command(rename(title))))
            .collect();
        for future in &mut futures {
            poll_pending(future.as_mut());
        }
        let requests: Vec<_> = (0..3).map(|_| request(&outgoing)).collect();
        assert!(outgoing.try_recv().is_err(), "all three were sent unacked");
        let ids: Vec<_> = requests.iter().map(|r| r.id).collect();
        let keys: Vec<_> = link
            .pending_commands()
            .into_iter()
            .map(|(key, _)| Some(key))
            .collect();
        assert_eq!(
            requests.iter().map(|r| r.key.clone()).collect::<Vec<_>>(),
            keys
        );
        assert_eq!(pending_titles(&link), ["0", "1", "2"]);
        push_ack(
            &incoming,
            pump.as_mut(),
            ids[1],
            Err(error("rejected", "no")),
        );
        assert_eq!(pending_titles(&link), ["0", "2"]);
        assert_eq!(
            poll_ready(futures[1].as_mut()).unwrap_err().code,
            "rejected"
        );
        assert_eq!(link.failed_commands().len(), 1);
        for (index, id) in [(0, ids[0]), (2, ids[2])] {
            push_ack(&incoming, pump.as_mut(), id, Ok(CommandResponse::Unit));
            assert_eq!(
                poll_ready(futures[index].as_mut()).unwrap(),
                CommandResponse::Unit
            );
        }
        assert!(link.pending_commands().is_empty());
        assert!(outgoing.try_recv().is_err(), "nothing was resent");
        link.close();
        poll_ready(pump.as_mut());
    }

    #[test]
    fn reconnect_resends_every_unacked_write_in_order_under_its_original_key() {
        let (link, outgoing, incoming) = unbounded_link();
        let mut pump = std::pin::pin!(link.pump());
        for title in 0..3 {
            link.dispatch(rename(title)).unwrap();
        }
        let first: Vec<_> = (0..3).map(|_| request(&outgoing)).collect();
        push_ack(
            &incoming,
            pump.as_mut(),
            first[0].id,
            Ok(CommandResponse::Unit),
        );
        assert_eq!(pending_titles(&link), ["1", "2"]);
        set_reconnecting(&link);
        assert!(outgoing.try_recv().is_err(), "nothing goes out while down");
        set_syncing(&link);
        let resent: Vec<_> = (0..2).map(|_| request(&outgoing)).collect();
        assert!(outgoing.try_recv().is_err());
        for (original, again) in first[1..].iter().zip(&resent) {
            assert_eq!(original.key, again.key);
            assert_eq!(original.payload, again.payload);
        }
        link.close();
        poll_ready(pump.as_mut());
    }

    #[test]
    fn reconnect_resends_only_messages_refused_for_an_unloaded_thread_after_the_subscriptions() {
        let (link, outgoing, incoming) = unbounded_link();
        let mut pump = std::pin::pin!(link.pump());
        link.subscribe(Subscription::new(Topic::SessionEvents {
            session_id: "one".into(),
        }))
        .unwrap();
        outgoing.try_recv().unwrap();
        let refusals = [
            (message("first"), ProtocolError::UNKNOWN_SESSION),
            (message("declined"), "rejected"),
            (rename(0), ProtocolError::UNKNOWN_SESSION),
            (message("second"), ProtocolError::UNKNOWN_SESSION),
        ];
        let refused: Vec<_> = refusals
            .iter()
            .map(|(command, code)| {
                link.dispatch(command.clone()).unwrap();
                let sent = request(&outgoing);
                push_ack(&incoming, pump.as_mut(), sent.id, Err(error(code, "no")));
                sent
            })
            .collect();
        assert!(
            outgoing.try_recv().is_err(),
            "left before the link returned"
        );
        set_reconnecting(&link);
        set_syncing(&link);
        assert!(matches!(
            request(&outgoing).payload,
            ClientPayload::Subscribe(_)
        ));
        let again: Vec<_> = (0..2).map(|_| request(&outgoing)).collect();
        assert!(outgoing.try_recv().is_err());
        for (sent, again) in [&refused[0], &refused[3]].into_iter().zip(&again) {
            assert_eq!(again.payload, sent.payload);
            assert!(again.key.is_some());
            assert_ne!(again.key, sent.key);
        }
        assert_eq!(
            link.failed_commands()
                .into_iter()
                .map(|(entry, _)| Some(entry.key))
                .collect::<Vec<_>>(),
            [refused[1].key.clone(), refused[2].key.clone()]
        );
        link.close();
        poll_ready(pump.as_mut());
    }

    #[test]
    fn a_full_outgoing_channel_pauses_the_flush_and_a_later_one_resumes_in_order() {
        let (to_host, outgoing) = async_channel::bounded(2);
        let (incoming, from_host) = async_channel::unbounded();
        let link = HostLink::new(to_host, from_host);
        let mut pump = std::pin::pin!(link.pump());
        for title in 0..4 {
            link.dispatch(rename(title)).unwrap();
        }
        assert_eq!(pending_titles(&link), ["0", "1", "2", "3"]);
        let first = request(&outgoing);
        push_ack(
            &incoming,
            pump.as_mut(),
            first.id,
            Ok(CommandResponse::Unit),
        );
        let second = request(&outgoing);
        let third = request(&outgoing);
        assert!(outgoing.try_recv().is_err());
        push_ack(
            &incoming,
            pump.as_mut(),
            second.id,
            Ok(CommandResponse::Unit),
        );
        let fourth = request(&outgoing);
        let titles: Vec<_> = [first, second, third, fourth]
            .iter()
            .map(|r| match &r.payload {
                ClientPayload::Command(Command::RenameSession { title, .. }) => title.clone(),
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(titles, ["0", "1", "2", "3"]);
        link.close();
        poll_ready(pump.as_mut());
    }

    #[test]
    fn a_write_the_transport_refused_goes_out_when_it_takes_a_line() {
        let (to_host, transport) = outgoing::channel();
        let (_incoming, from_host) = async_channel::unbounded();
        let link = HostLink::new(to_host, from_host);
        let mut pump = std::pin::pin!(link.pump());
        for _ in 0..outgoing::MAX_LINES {
            link.dispatch(Command::OpenLatestSession).unwrap();
        }
        link.dispatch(rename(0)).unwrap();
        poll_pending(pump.as_mut());
        let mut taken = Vec::new();
        while let Some(line) = smol::future::block_on(smol::future::poll_once(transport.recv())) {
            taken.push(line.unwrap());
        }
        assert_eq!(taken.len(), outgoing::MAX_LINES, "the write went out early");
        transport.sent(&taken[0]);
        poll_pending(pump.as_mut());
        let line = smol::future::block_on(smol::future::poll_once(transport.recv()))
            .expect("the refused write was not sent")
            .unwrap();
        assert!(matches!(
            tcode_protocol::decode_client_line(&line).unwrap().payload,
            ClientPayload::Command(Command::RenameSession { .. })
        ));
        link.close();
        poll_ready(pump.as_mut());
    }

    #[test]
    fn inflight_query_fails_immediately_on_disconnect() {
        let (link, outgoing, _incoming) = unbounded_link();
        let mut pump = std::pin::pin!(link.pump());
        let mut query = std::pin::pin!(link.query(Query::Ping));
        poll_pending(query.as_mut());
        outgoing.try_recv().unwrap();
        set_reconnecting(&link);
        poll_pending(pump.as_mut());
        assert_eq!(poll_ready(query.as_mut()).unwrap_err().code, "disconnected");
    }

    #[test]
    fn an_answer_that_arrived_before_the_connection_dropped_reaches_its_request() {
        let (link, outgoing, incoming) = unbounded_link();
        let mut pump = std::pin::pin!(link.pump());
        let mut query = std::pin::pin!(link.query(Query::Ping));
        poll_pending(query.as_mut());
        let id = request(&outgoing).id;
        incoming
            .try_send(format!(
                "{}\n",
                serde_json::json!({"type": "query_result", "content": {"id": id, "result": {"Ok": {"type": "pong"}}}})
            ))
            .unwrap();
        set_reconnecting(&link);
        poll_pending(pump.as_mut());
        assert!(matches!(
            poll_ready(query.as_mut()),
            Ok(tcode_protocol::QueryResponse::Pong)
        ));
    }

    #[test]
    fn a_pull_request_action_in_flight_fails_on_disconnect_and_is_not_resent() {
        let (link, outgoing, _incoming) = unbounded_link();
        let mut action = std::pin::pin!(link.command(Command::RunPullRequestAction {
            session_id: "one".into(),
            key: serde_json::from_value(
                serde_json::json!({"host": "github.com", "repository": "octo/repo", "number": 7}),
            )
            .unwrap(),
            action: tcode_protocol::PullRequestAction::Comment {
                body: "Once".into(),
            },
        }));
        let mut pump = std::pin::pin!(link.pump());
        poll_pending(action.as_mut());
        assert_eq!(request(&outgoing).key, None);
        set_reconnecting(&link);
        poll_pending(pump.as_mut());
        assert_eq!(
            poll_ready(action.as_mut()).unwrap_err().code,
            "disconnected"
        );
        set_syncing(&link);
        assert!(outgoing.try_recv().is_err(), "nothing was resent");
        assert!(link.pending_commands().is_empty());
    }

    #[test]
    fn a_full_transport_queue_rejects_a_request() {
        let (outgoing, _receiver) = outgoing::channel();
        let (_incoming, from_host) = async_channel::unbounded();
        let link = HostLink::new(outgoing, from_host);
        for _ in 0..outgoing::MAX_LINES {
            link.dispatch(Command::OpenLatestSession).unwrap();
        }
        let error = smol::block_on(link.command(Command::OpenLatestSession)).unwrap_err();
        assert_eq!(error.code, "queue_full");
    }

    #[test]
    fn a_path_change_while_syncing_does_not_restart_the_sync() {
        let (link, outgoing, _incoming) = unbounded_link();
        let subscription = Subscription::new(Topic::SessionEvents {
            session_id: "one".into(),
        });
        link.subscribe(subscription.clone()).unwrap();
        outgoing.try_recv().unwrap();
        set_syncing(&link);
        let req = request(&outgoing);
        assert!(outgoing.try_recv().is_err());
        let lan = tcode_protocol::PathInfo {
            direct: true,
            relay: None,
            lan: true,
            probing_direct: false,
            unmetered: false,
        };
        link.set_connection_state(ConnectionState::Syncing {
            path: Some(lan.clone()),
        });
        assert!(outgoing.try_recv().is_err(), "the path alone resubscribed");
        assert_eq!(
            link.connection_state(),
            ConnectionState::Syncing { path: Some(lan) }
        );
        let reply = EventEnvelope {
            request_id: Some(req.id),
            topic: subscription.topic,
            event: ServerEvent::SessionSnapshot {
                total: 0,
                total_turns: 0,
                truncated: false,
                from: 0,
                end: 0,
                records: vec![],
            },
        };
        assert!(link.subscription_reply_is_current(&reply));
    }

    #[test]
    fn hello_rejection_reasons_preserve_legacy_retry_behavior() {
        for (wire, expected) in [
            (Some("token"), ConnectionFailure::AuthenticationRejected),
            (Some("protocol"), ConnectionFailure::ProtocolMismatch(None)),
            (None, ConnectionFailure::Unreachable(None)),
            (
                Some("future reason"),
                ConnectionFailure::Unreachable(Some("future reason".into())),
            ),
        ] {
            assert_eq!(ConnectionFailure::hello_rejected(wire, None), expected);
        }
    }

    #[test]
    fn reconnect_replays_the_cursor_applied_by_the_store() {
        let (link, outgoing, _incoming) = unbounded_link();
        link.subscribe(Subscription::new(Topic::Scope)).unwrap();
        outgoing.try_recv().unwrap();
        let topic = Topic::SessionEvents {
            session_id: "one".into(),
        };
        link.subscribe(Subscription::new(topic.clone())).unwrap();
        outgoing.try_recv().unwrap();
        link.remember_after(&topic, 7);
        assert!(outgoing.try_recv().is_err(), "remembering asks for nothing");
        set_reconnecting(&link);
        set_syncing(&link);
        let scope = request(&outgoing);
        assert!(matches!(
            scope.payload,
            ClientPayload::Subscribe(Subscription {
                topic: Topic::Scope,
                ..
            })
        ));

        let replay = request(&outgoing);
        assert_eq!(
            replay.payload,
            ClientPayload::Subscribe(Subscription {
                known_index: None,
                topic: topic.clone(),
                after: Some(7),
            })
        );
        let queued_reply = EventEnvelope {
            request_id: Some(replay.id),
            topic: topic.clone(),
            event: ServerEvent::SessionSnapshot {
                total: 0,
                total_turns: 0,
                truncated: false,
                from: 0,
                end: 0,
                records: vec![],
            },
        };
        assert!(link.subscription_reply_is_current(&queued_reply));
        link.unsubscribe(Subscription {
            known_index: None,
            topic,
            after: None,
        })
        .unwrap();
        assert!(!link.subscription_reply_is_current(&queued_reply));
    }

    #[test]
    fn a_machine_that_gave_up_queued_events_is_asked_for_them_from_the_applied_cursor() {
        let (link, outgoing, incoming) = unbounded_link();
        let topic = Topic::SessionEvents {
            session_id: "one".into(),
        };
        link.subscribe(Subscription::new(topic.clone())).unwrap();
        outgoing.try_recv().unwrap();
        link.remember_after(&topic, 7);
        let mut pump = std::pin::pin!(link.pump());
        incoming
            .try_send("{\"type\":\"resubscribe\"}\n".into())
            .unwrap();
        poll_pending(pump.as_mut());
        assert_eq!(
            request(&outgoing).payload,
            ClientPayload::Subscribe(Subscription {
                known_index: None,
                topic,
                after: Some(7),
            })
        );
    }
}

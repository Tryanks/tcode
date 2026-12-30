use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use async_channel::{Receiver, Sender};
use tcode_client::attachment::{AttachmentMessage, AttachmentPolicy};
use tcode_protocol::{Principal, encode_line};

mod outbox;
use outbox::{Behind, Outbox};

pub struct Connection {
    pub to_host: Sender<String>,
    pub from_host: Receiver<String>,
}

#[derive(Clone)]
pub struct HostMux {
    inner: Arc<Inner>,
}

struct Inner {
    ingress: Sender<Ingress>,
    next_connection: AtomicU64,
    originals: Option<Arc<dyn tcode_client::original::OriginalBackend>>,
    machines: Option<tcode_client::machines::MachineLink>,
    originals_open: std::sync::Mutex<usize>,
    original_released: tokio::sync::Notify,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    Every,
    Within(Vec<String>),
    Named,
}

impl Reach {
    fn of(&self, group: Option<String>) -> Option<Vec<String>> {
        match (self, group) {
            (Self::Every, _) => None,
            (Self::Within(groups), Some(group)) if groups.contains(&group) => Some(vec![group]),
            (Self::Within(groups), _) => Some(groups.clone()),
            (Self::Named, group) => Some(group.into_iter().collect()),
        }
    }
}

#[derive(Clone)]
struct Caller {
    principal: serde_json::Value,
    policy: AttachmentPolicy,
    reach: Reach,
}

impl Caller {
    fn message(&self, mut value: serde_json::Value) -> AttachmentMessage {
        let named = value.as_object_mut().and_then(|line| {
            line.remove("reach");
            line.remove("group")
        });
        let named = named.and_then(|group| group.as_str().map(str::to_owned));
        value["principal"] = self.principal.clone();
        if let Some(reach) = self.reach.of(named) {
            value["reach"] = reach.into();
        }
        AttachmentMessage {
            line: encode_line(&value).unwrap(),
            policy: self.policy,
        }
    }
}

struct Attachment {
    outbox: Outbox,
    caller: Caller,
}

enum Ingress {
    Add(u64, Box<Attachment>),
    Line(u64, String),
    Closed(u64),
    Observe(Caller),
}

impl HostMux {
    pub fn new(to_host: Sender<AttachmentMessage>, from_host: Receiver<String>) -> Self {
        let (ingress, ingress_rx) = async_channel::unbounded();
        std::thread::Builder::new()
            .name("tcode-mux".into())
            .spawn(move || futures_lite::future::block_on(pump(to_host, from_host, ingress_rx)))
            .expect("failed to spawn mux thread");
        Self {
            inner: Arc::new(Inner {
                ingress,
                next_connection: AtomicU64::new(1),
                originals: None,
                machines: None,
                originals_open: Default::default(),
                original_released: tokio::sync::Notify::new(),
            }),
        }
    }

    pub fn with_original_backend(
        mut self,
        backend: Arc<dyn tcode_client::original::OriginalBackend>,
    ) -> Self {
        Arc::get_mut(&mut self.inner).unwrap().originals = Some(backend);
        self
    }

    pub fn with_machine_link(mut self, link: tcode_client::machines::MachineLink) -> Self {
        Arc::get_mut(&mut self.inner).unwrap().machines = Some(link);
        self
    }

    pub(crate) fn machine_link(&self) -> Option<&tcode_client::machines::MachineLink> {
        self.inner.machines.as_ref()
    }

    pub(crate) async fn open_original(
        &self,
        principal: Principal,
        target: tcode_protocol::OriginalTarget,
        policy: AttachmentPolicy,
    ) -> Result<AdmittedOriginal, tcode_protocol::ProtocolError> {
        if !policy.bulk_stream {
            return Err(tcode_client::original::error(
                "attachment has no bulk stream",
            ));
        }
        let permit = loop {
            let released = self.inner.original_released.notified();
            let mut released = std::pin::pin!(released);
            released.as_mut().enable();
            {
                let mut open = self.inner.originals_open.lock().unwrap();
                if policy.transfers.is_none_or(|most| *open < most) {
                    *open += 1;
                    break OriginalPermit {
                        inner: self.inner.clone(),
                    };
                }
            }
            released.await;
        };
        let backend = self
            .inner
            .originals
            .as_ref()
            .ok_or_else(|| tcode_client::original::error("original backend unavailable"))?;
        let source = backend.open(principal, target).await?;
        Ok(AdmittedOriginal {
            source,
            _permit: permit,
        })
    }

    pub fn observe(&self, principal: Principal) {
        let _ = self.inner.ingress.try_send(Ingress::Observe(Caller {
            principal: serde_json::to_value(principal).unwrap(),
            policy: AttachmentPolicy::LOCAL,
            reach: Reach::Within(Vec::new()),
        }));
    }

    pub fn attach(&self, principal: Principal, policy: AttachmentPolicy) -> Connection {
        self.attach_within(principal, policy, Reach::Every)
    }

    pub(crate) fn attach_within(
        &self,
        principal: Principal,
        policy: AttachmentPolicy,
        reach: Reach,
    ) -> Connection {
        let connection_id = self.inner.next_connection.fetch_add(1, Ordering::Relaxed);
        let (client_tx, client_rx) = async_channel::unbounded();
        let (output_tx, forward, output_rx) = Outbox::new(client_rx.clone(), policy.queue);
        let ingress = self.inner.ingress.clone();
        let _ = ingress.try_send(Ingress::Add(
            connection_id,
            Box::new(Attachment {
                outbox: output_tx,
                caller: Caller {
                    principal: serde_json::to_value(principal).unwrap(),
                    policy,
                    reach,
                },
            }),
        ));
        std::thread::Builder::new()
            .name(format!("tcode-mux-{connection_id}"))
            .spawn(move || {
                futures_lite::future::block_on(futures_lite::future::race(
                    async {
                        while let Ok(line) = client_rx.recv().await {
                            if ingress
                                .send(Ingress::Line(connection_id, line))
                                .await
                                .is_err()
                            {
                                client_rx.close();
                                std::future::pending::<()>().await;
                            }
                        }
                    },
                    forward,
                ));
                client_rx.close();
                let _ = ingress.send_blocking(Ingress::Closed(connection_id));
            })
            .expect("failed to spawn mux connection thread");
        Connection {
            to_host: client_tx,
            from_host: output_rx,
        }
    }
}

pub(crate) struct AdmittedOriginal {
    pub source: tcode_client::original::OriginalSource,
    _permit: OriginalPermit,
}

struct OriginalPermit {
    inner: Arc<Inner>,
}
impl Drop for OriginalPermit {
    fn drop(&mut self) {
        *self.inner.originals_open.lock().unwrap() -= 1;
        self.inner.original_released.notify_waiters();
    }
}

async fn pump(
    to_host: Sender<AttachmentMessage>,
    from_host: Receiver<String>,
    ingress: Receiver<Ingress>,
) {
    let mut clients = HashMap::<u64, Box<Attachment>>::new();
    let mut subscriptions = HashMap::<u64, HashSet<String>>::new();
    let mut routes = HashMap::<u64, (u64, u64)>::new();
    let mut pending_subscriptions = HashMap::<u64, String>::new();
    let mut deferred_unsubscribes = HashMap::<String, Caller>::new();
    let mut next_global_id = 1_u64;

    loop {
        enum Input {
            Client(Result<Ingress, async_channel::RecvError>),
            Host(Result<String, async_channel::RecvError>),
        }
        let input =
            futures_lite::future::race(async { Input::Client(ingress.recv().await) }, async {
                Input::Host(from_host.recv().await)
            })
            .await;
        match input {
            Input::Client(Ok(Ingress::Add(id, attachment))) => {
                clients.insert(id, attachment);
                subscriptions.insert(id, HashSet::new());
            }
            Input::Client(Ok(Ingress::Observe(caller))) => {
                let ping = serde_json::json!({
                    "id": 0,
                    "payload": {"type": "query", "content": {"type": "ping"}},
                });
                if to_host.send(caller.message(ping)).await.is_err() {
                    break;
                }
            }
            Input::Client(Ok(Ingress::Closed(id))) => {
                let Some(attachment) = clients.remove(&id) else {
                    continue;
                };
                if end_subscriptions(
                    id,
                    &attachment.caller,
                    &mut subscriptions,
                    &mut pending_subscriptions,
                    &mut routes,
                    &mut deferred_unsubscribes,
                    &to_host,
                )
                .await
                .is_err()
                {
                    return;
                }
                subscriptions.remove(&id);
                routes.retain(|_, route| route.0 != id);
            }
            Input::Client(Ok(Ingress::Line(connection_id, line))) => {
                if !clients.contains_key(&connection_id) {
                    continue;
                }
                let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&line) else {
                    continue;
                };
                let Some(local_id) = value.get("id").and_then(serde_json::Value::as_u64) else {
                    continue;
                };
                if let Some((kind, topic)) = subscription_change(&value) {
                    let topics = subscriptions.entry(connection_id).or_default();
                    if kind == "subscribe" {
                        pending_subscriptions.insert(next_global_id, topic.clone());
                    } else {
                        topics.remove(&topic);
                        if let Ok(tcode_protocol::Topic::Terminal { terminal_id }) =
                            serde_json::from_str(&topic)
                            && let Some(sender) = clients.get(&connection_id)
                        {
                            sender.outbox.forget_terminal(terminal_id);
                        }
                        pending_subscriptions.retain(|global_id, pending_topic| {
                            pending_topic != &topic
                                || routes
                                    .get(global_id)
                                    .is_none_or(|route| route.0 != connection_id)
                        });
                        let another_subscriber =
                            subscriptions.values().any(|topics| topics.contains(&topic));
                        if another_subscriber
                            || pending_subscriptions
                                .values()
                                .any(|pending| pending == &topic)
                        {
                            if !another_subscriber {
                                deferred_unsubscribes
                                    .insert(topic.clone(), clients[&connection_id].caller.clone());
                            }
                            let ack = tcode_protocol::HostMessage::Ack {
                                id: local_id,
                                result: Ok(tcode_protocol::CommandResponse::Unit),
                            };
                            if let Some(sender) = clients.get(&connection_id) {
                                sender.outbox.send_ack(encode_line(&ack).unwrap());
                            }
                            continue;
                        }
                        deferred_unsubscribes.remove(&topic);
                    }
                }
                let Some(attachment) = clients.get(&connection_id) else {
                    continue;
                };
                value["id"] = next_global_id.into();
                routes.insert(next_global_id, (connection_id, local_id));
                next_global_id = next_global_id.wrapping_add(1).max(1);
                if to_host
                    .send(attachment.caller.message(value))
                    .await
                    .is_err()
                {
                    break;
                }
            }
            Input::Client(Err(_)) | Input::Host(Err(_)) => break,
            Input::Host(Ok(line)) => {
                let Ok(header) = serde_json::from_str::<HostLine>(&line) else {
                    continue;
                };
                match header.kind.as_ref() {
                    "event" => {
                        let Some(HostContent {
                            request_id,
                            topic: Some(topic),
                            event,
                        }) = header.content
                        else {
                            continue;
                        };
                        let Ok(topic) = serde_json::to_string(&topic) else {
                            continue;
                        };
                        let terminal = event.as_ref().is_some_and(|event| {
                            matches!(event.kind.as_ref(), "terminal_frame" | "terminal_delta")
                        });
                        let mut behind = Vec::new();
                        if let Some(request_id) = request_id {
                            if let Some((connection_id, local_id)) =
                                routes.get(&request_id).copied()
                            {
                                if pending_subscriptions.get(&request_id) == Some(&topic) {
                                    pending_subscriptions.remove(&request_id);
                                    deferred_unsubscribes.remove(&topic);
                                    if let Some(topics) = subscriptions.get_mut(&connection_id) {
                                        topics.insert(topic.clone());
                                    }
                                }
                                if subscriptions
                                    .get(&connection_id)
                                    .is_some_and(|topics| topics.contains(&topic))
                                    && let Some(sender) = clients.get(&connection_id)
                                {
                                    let sent = if terminal {
                                        match tcode_protocol::decode_host_line(&line) {
                                            Ok(tcode_protocol::HostMessage::Event(
                                                mut envelope,
                                            )) => {
                                                envelope.request_id = Some(local_id);
                                                sender.outbox.send_terminal(envelope)
                                            }
                                            _ => Ok(()),
                                        }
                                    } else if let Ok(mut value) =
                                        serde_json::from_str::<serde_json::Value>(&line)
                                    {
                                        value["content"]["request_id"] = local_id.into();
                                        let line = encode_line(&value).unwrap();
                                        let line = match sender.caller.policy.line_limit() {
                                            Some(limit) if line.len() > limit => {
                                                within_a_line(&line)
                                            }
                                            _ => Some(line),
                                        };
                                        line.map_or(Ok(()), |line| {
                                            sender.outbox.send_event(line, None)
                                        })
                                    } else {
                                        Ok(())
                                    };
                                    if let Err(Behind::Resubscribes) = sent {
                                        behind.push(connection_id);
                                    }
                                }
                            }
                        } else {
                            let replace = event
                                .as_ref()
                                .map(|event| event.kind.as_ref())
                                .filter(|kind| {
                                    matches!(
                                        *kind,
                                        "session_plan_replaced"
                                            | "git_status_replaced"
                                            | "command_output_replaced"
                                            | "providers_replaced"
                                            | "index_summary_replaced"
                                            | "preview_session_replaced"
                                            | "preview_rendering_replaced"
                                            | "dev_servers_replaced"
                                            | "storage_migration_replaced"
                                            | "disk_usage_replaced"
                                            | "project_moves_replaced"
                                            | "speech_model_replaced"
                                    )
                                })
                                .map(|kind| format!("{kind}:{topic}"));
                            let mut envelope = None;
                            let mut shortened = None;
                            for (id, sender) in &clients {
                                if !subscriptions
                                    .get(id)
                                    .is_some_and(|topics| topics.contains(&topic))
                                {
                                    continue;
                                }
                                let sent = if terminal {
                                    let envelope = envelope.get_or_insert_with(|| {
                                        match tcode_protocol::decode_host_line(&line) {
                                            Ok(tcode_protocol::HostMessage::Event(envelope)) => {
                                                Some(envelope)
                                            }
                                            _ => None,
                                        }
                                    });
                                    envelope.as_ref().map_or(Ok(()), |envelope| {
                                        sender.outbox.send_terminal(envelope.clone())
                                    })
                                } else if sender
                                    .caller
                                    .policy
                                    .line_limit()
                                    .is_some_and(|limit| line.len() > limit)
                                {
                                    shortened
                                        .get_or_insert_with(|| within_a_line(&line))
                                        .clone()
                                        .map_or(Ok(()), |line| {
                                            sender.outbox.send_event(line, replace.clone())
                                        })
                                } else {
                                    sender.outbox.send_event(line.clone(), replace.clone())
                                };
                                if let Err(Behind::Resubscribes) = sent {
                                    behind.push(*id);
                                }
                            }
                        }
                        for id in behind {
                            let Some(attachment) = clients.get(&id) else {
                                continue;
                            };
                            if end_subscriptions(
                                id,
                                &attachment.caller,
                                &mut subscriptions,
                                &mut pending_subscriptions,
                                &mut routes,
                                &mut deferred_unsubscribes,
                                &to_host,
                            )
                            .await
                            .is_err()
                            {
                                return;
                            }
                        }
                    }
                    "ack" | "query_result" => {
                        let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&line) else {
                            continue;
                        };
                        let Some(global_id) = value
                            .get("content")
                            .and_then(|content| content.get("id"))
                            .and_then(serde_json::Value::as_u64)
                        else {
                            continue;
                        };
                        let Some((connection_id, local_id)) = routes.remove(&global_id) else {
                            continue;
                        };
                        if let Some(topic) = pending_subscriptions.remove(&global_id) {
                            if value["type"] == "ack"
                                && value["content"]["result"].get("Ok").is_some()
                            {
                                if let Some(topics) = subscriptions.get_mut(&connection_id) {
                                    topics.insert(topic.clone());
                                }
                                deferred_unsubscribes.remove(&topic);
                            } else if let Some(caller) = deferred_unsubscribes.remove(&topic)
                                && release_subscription(
                                    topic,
                                    caller,
                                    &subscriptions,
                                    &pending_subscriptions,
                                    &mut deferred_unsubscribes,
                                    &to_host,
                                )
                                .await
                                .is_err()
                            {
                                return;
                            }
                        }
                        value["content"]["id"] = local_id.into();
                        if let Some(attachment) = clients.get(&connection_id) {
                            let mut line = encode_line(&value).unwrap();
                            let refusal = match attachment.caller.policy.line_limit() {
                                Some(limit) if line.len() > limit => {
                                    Some(reply_too_large(line.len(), limit))
                                }
                                _ if value["type"] == "query_result"
                                    && !attachment.outbox.has_room_for_reply(line.len()) =>
                                {
                                    Some(replies_waiting(line.len()))
                                }
                                _ => None,
                            };
                            if let Some(refusal) = refusal {
                                value["content"]["result"] = serde_json::json!({ "Err": refusal });
                                line = encode_line(&value).unwrap();
                            }
                            attachment.outbox.send_ack(line);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn within_a_line(line: &str) -> Option<String> {
    let Ok(tcode_protocol::HostMessage::Event(mut envelope)) =
        tcode_protocol::decode_host_line(line)
    else {
        return None;
    };
    envelope.event = match &envelope.event {
        tcode_protocol::ServerEvent::SessionEvent(record) => {
            let bytes = serde_json::to_vec(record).ok()?.len() as u64;
            tcode_protocol::ServerEvent::SessionEvent(record.withheld(bytes, None))
        }
        _ => tcode_protocol::ServerEvent::Unreadable(tcode_protocol::ProtocolError::new(
            tcode_protocol::ProtocolError::EVENT_TOO_LARGE,
            format!(
                "The machine's update takes {} bytes to send, more than one line to this device \
                 can carry.",
                line.len()
            ),
        )),
    };
    encode_line(&tcode_protocol::HostMessage::Event(envelope)).ok()
}

fn replies_waiting(bytes: usize) -> tcode_protocol::ProtocolError {
    tcode_protocol::ProtocolError::new(
        tcode_protocol::ProtocolError::REPLIES_WAITING,
        format!(
            "This {bytes} byte reply was not sent: the replies already waiting for this device \
             fill what the machine holds for it. Ask again once they have arrived."
        ),
    )
}

async fn end_subscriptions(
    id: u64,
    caller: &Caller,
    subscriptions: &mut HashMap<u64, HashSet<String>>,
    pending_subscriptions: &mut HashMap<u64, String>,
    routes: &mut HashMap<u64, (u64, u64)>,
    deferred_unsubscribes: &mut HashMap<String, Caller>,
    to_host: &Sender<AttachmentMessage>,
) -> Result<(), async_channel::SendError<AttachmentMessage>> {
    let mut topics = subscriptions
        .get_mut(&id)
        .map(std::mem::take)
        .unwrap_or_default();
    pending_subscriptions.retain(|global_id, topic| {
        if routes.get(global_id).is_some_and(|route| route.0 == id) {
            topics.insert(topic.clone());
            routes.remove(global_id);
            false
        } else {
            true
        }
    });
    for topic in topics {
        release_subscription(
            topic,
            caller.clone(),
            subscriptions,
            pending_subscriptions,
            deferred_unsubscribes,
            to_host,
        )
        .await?;
    }
    Ok(())
}

fn reply_too_large(bytes: usize, limit: usize) -> tcode_protocol::ProtocolError {
    tcode_protocol::ProtocolError {
        code: "reply_too_large".into(),
        message: format!(
            "The reply takes {bytes} bytes to send, more than the {limit} bytes one reply to \
             this device can carry."
        ),
    }
}

#[derive(serde::Deserialize)]
struct HostLine<'a> {
    #[serde(rename = "type", borrow)]
    kind: std::borrow::Cow<'a, str>,
    #[serde(default, borrow)]
    content: Option<HostContent<'a>>,
}

#[derive(serde::Deserialize)]
struct HostContent<'a> {
    #[serde(default)]
    request_id: Option<u64>,
    #[serde(default)]
    topic: Option<serde_json::Value>,
    #[serde(default, borrow)]
    event: Option<EventKind<'a>>,
}

#[derive(serde::Deserialize)]
struct EventKind<'a> {
    #[serde(rename = "type", borrow)]
    kind: std::borrow::Cow<'a, str>,
}

async fn release_subscription(
    topic: String,
    caller: Caller,
    subscriptions: &HashMap<u64, HashSet<String>>,
    pending: &HashMap<u64, String>,
    deferred: &mut HashMap<String, Caller>,
    to_host: &Sender<AttachmentMessage>,
) -> Result<(), async_channel::SendError<AttachmentMessage>> {
    if subscriptions.values().any(|topics| topics.contains(&topic)) {
        deferred.remove(&topic);
        return Ok(());
    }
    if pending.values().any(|pending| pending == &topic) {
        deferred.insert(topic, caller);
        return Ok(());
    }
    deferred.remove(&topic);
    let topic: serde_json::Value = serde_json::from_str(&topic).unwrap();
    let unsubscribe = serde_json::json!({
        "id": 0,
        "payload": {"type": "unsubscribe", "content": {"topic": topic}},
    });
    to_host.send(caller.message(unsubscribe)).await
}

fn subscription_change(value: &serde_json::Value) -> Option<(&str, String)> {
    let payload = value.get("payload")?;
    let kind = payload.get("type")?.as_str()?;
    if !matches!(kind, "subscribe" | "unsubscribe") {
        return None;
    }
    Some((
        kind,
        serde_json::to_string(payload.get("content")?.get("topic")?).ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    type HostRx = async_channel::Receiver<tcode_client::attachment::AttachmentMessage>;

    fn mux_setup() -> (HostMux, HostRx, async_channel::Sender<String>) {
        let (to_host, host_rx) = async_channel::unbounded();
        let (host_tx, from_host) = async_channel::unbounded();
        (HostMux::new(to_host, from_host), host_rx, host_tx)
    }

    fn net(mux: &HostMux, principal: Principal) -> Connection {
        mux.attach(
            principal,
            tcode_client::attachment::AttachmentPolicy::network(),
        )
    }

    fn send_sub(conn: &Connection, kind: &str, id: u64, topic: &serde_json::Value) {
        let msg =
            serde_json::json!({"id": id, "payload": {"type": kind, "content": {"topic": topic}}});
        conn.to_host
            .send_blocking(encode_line(&msg).unwrap())
            .unwrap();
    }

    fn next_fwd(host_rx: &HostRx) -> serde_json::Value {
        serde_json::from_str(&host_rx.recv_blocking().unwrap().line).unwrap()
    }

    fn send_ack(
        host_tx: &async_channel::Sender<String>,
        id: u64,
        result: Result<tcode_protocol::CommandResponse, tcode_protocol::ProtocolError>,
    ) {
        host_tx
            .send_blocking(encode_line(&tcode_protocol::HostMessage::Ack { id, result }).unwrap())
            .unwrap();
    }

    fn recv_msg(conn: &Connection) -> tcode_protocol::HostMessage {
        tcode_protocol::decode_host_line(&conn.from_host.recv_blocking().unwrap()).unwrap()
    }

    #[test]
    fn only_subscribers_receive_events_and_last_unsubscribe_releases_topic() {
        let (mux, host_rx, host_tx) = mux_setup();
        let (one, two) = (net(&mux, Principal::Full), net(&mux, Principal::Full));
        let session_topic =
            serde_json::json!({"type":"session_events","content":{"session_id":"one"}});
        let approve = |c: &Connection| {
            let fwd = next_fwd(&host_rx);
            send_ack(
                &host_tx,
                fwd["id"].as_u64().unwrap(),
                Ok(tcode_protocol::CommandResponse::Unit),
            );
            assert!(matches!(
                recv_msg(c),
                tcode_protocol::HostMessage::Ack { result: Ok(_), .. }
            ));
        };
        send_sub(&one, "subscribe", 1, &session_topic);
        approve(&one);
        let event = r#"{"type":"event","content":{"topic":{"type":"session_events","content":{"session_id":"one"}},"event":{"type":"session_snapshot","content":{"from":0,"end":0,"records":[],"total":0,"total_turns":0,"truncated":false}}}}"#;
        host_tx.send_blocking(event.into()).unwrap();
        assert_eq!(one.from_host.recv_blocking().unwrap(), event);
        assert!(two.from_host.try_recv().is_err());
        send_sub(&two, "subscribe", 2, &session_topic);
        approve(&two);
        send_sub(&one, "unsubscribe", 3, &session_topic);
        assert!(one.from_host.recv_blocking().unwrap().contains("ack"));
        assert!(
            host_rx.try_recv().is_err(),
            "another client still owns this subscription"
        );
        host_tx.send_blocking(event.into()).unwrap();
        assert_eq!(two.from_host.recv_blocking().unwrap(), event);
        assert!(one.from_host.try_recv().is_err());

        let index_topic = serde_json::json!({"type":"index"});
        for client in [&one, &two] {
            send_sub(client, "subscribe", 4, &index_topic);
            approve(client);
        }
        drop(one.to_host);
        assert!(one.from_host.recv_blocking().is_err());
        let index_event = r#"{"type":"event","content":{"topic":{"type":"index"},"event":{"type":"index_snapshot","content":{"sessions":[],"projects":[],"worktree_shared":[],"archived_revision":0}}}}"#;
        host_tx.send_blocking(index_event.into()).unwrap();
        assert_eq!(two.from_host.recv_blocking().unwrap(), index_event);
        assert!(
            host_rx.try_recv().is_err(),
            "disconnecting keeps other Index subscription"
        );

        let pending = net(&mux, Principal::Full);
        let pending_topic =
            serde_json::json!({"type":"session_events","content":{"session_id":"cold"}});
        send_sub(&pending, "subscribe", 5, &pending_topic);
        let _ = host_rx.recv_blocking().unwrap();
        drop(pending.to_host);
        let unsub = next_fwd(&host_rx);
        assert_eq!(
            (
                &unsub["payload"]["type"],
                &unsub["payload"]["content"]["topic"],
                &unsub["principal"]
            ),
            (
                &serde_json::json!("unsubscribe"),
                &pending_topic,
                &serde_json::json!({"type":"full"})
            )
        );
        assert!(pending.from_host.recv_blocking().is_err());

        let (delayed, refused) = (net(&mux, Principal::Full), net(&mux, Principal::Full));
        send_sub(&delayed, "subscribe", 6, &pending_topic);
        let _ = host_rx.recv_blocking().unwrap();
        send_sub(&refused, "subscribe", 7, &pending_topic);
        let forwarded = next_fwd(&host_rx);
        drop(delayed.to_host);
        assert!(delayed.from_host.recv_blocking().is_err() && host_rx.try_recv().is_err());
        send_ack(
            &host_tx,
            forwarded["id"].as_u64().unwrap(),
            Err(tcode_protocol::ProtocolError::out_of_scope("cold thread")),
        );
        assert!(matches!(
            recv_msg(&refused),
            tcode_protocol::HostMessage::Ack {
                id: 7,
                result: Err(_)
            }
        ));
        let unsub = next_fwd(&host_rx);
        assert_eq!(
            (
                &unsub["payload"]["type"],
                &unsub["payload"]["content"]["topic"]
            ),
            (&serde_json::json!("unsubscribe"), &pending_topic)
        );
        drop(refused.to_host);
        assert!(refused.from_host.recv_blocking().is_err());
        drop(two.to_host);
        let mut released = HashSet::new();
        for _ in 0..2 {
            let unsub = next_fwd(&host_rx);
            assert_eq!(unsub["payload"]["type"], "unsubscribe");
            released.insert(unsub["payload"]["content"]["topic"].to_string());
        }
        assert_eq!(
            released,
            HashSet::from([session_topic.to_string(), index_topic.to_string()])
        );
    }

    #[test]
    fn lines_queued_before_a_client_ends_reach_the_host() {
        let (mux, host_rx, _host_tx) = mux_setup();
        let ping = |key: &str| {
            encode_line(&serde_json::json!({"id": 1, "key": key, "payload": {"type": "query", "content": {"type": "ping"}}})).unwrap()
        };
        let leaving = net(&mux, Principal::Full);
        leaving.to_host.send_blocking(ping("first")).unwrap();
        leaving.to_host.send_blocking(ping("second")).unwrap();
        leaving.to_host.close();
        assert!(leaving.from_host.recv_blocking().is_err());
        let marker = net(&mux, Principal::Full);
        marker.to_host.send_blocking(ping("marker")).unwrap();
        let mut forwarded = Vec::new();
        while forwarded.last().is_none_or(|k| k != "marker") {
            forwarded.push(next_fwd(&host_rx)["key"].as_str().unwrap().to_owned());
        }
        assert_eq!(forwarded, ["first", "second", "marker"]);
    }

    #[test]
    fn terminal_frames_reach_their_subscribers_intact() {
        use tcode_protocol::terminal::{TerminalDelta, TerminalFrame};
        use tcode_protocol::{EventEnvelope, HostMessage, ServerEvent, Topic};

        let (mux, host_rx, host_tx) = mux_setup();
        let topic = Topic::Terminal { terminal_id: 3 };
        let clients: Vec<_> = (0..2).map(|_| net(&mux, Principal::Full)).collect();
        let frame = TerminalFrame {
            cols: 80,
            rows: 24,
            ..TerminalFrame::default()
        };
        let topic_json = serde_json::to_value(&topic).unwrap();
        for (local_id, client) in [(7, &clients[0]), (8, &clients[1])] {
            send_sub(client, "subscribe", local_id, &topic_json);
            let global_id = next_fwd(&host_rx)["id"].as_u64().unwrap();
            let reply = |request_id| {
                HostMessage::Event(EventEnvelope {
                    request_id,
                    topic: topic.clone(),
                    event: ServerEvent::TerminalFrame {
                        terminal_id: 3,
                        frame: Box::new(frame.clone()),
                    },
                })
            };
            host_tx
                .send_blocking(encode_line(&reply(Some(global_id))).unwrap())
                .unwrap();
            assert_eq!(recv_msg(client), reply(Some(local_id)));
            send_ack(
                &host_tx,
                global_id,
                Ok(tcode_protocol::CommandResponse::Unit),
            );
            assert!(
                matches!(recv_msg(client), HostMessage::Ack { id, result: Ok(_) } if id == local_id)
            );
        }

        let delta = HostMessage::Event(EventEnvelope {
            request_id: None,
            topic,
            event: ServerEvent::TerminalDelta {
                terminal_id: 3,
                delta: Box::new(TerminalDelta {
                    cols: 80,
                    rows: 24,
                    bell: true,
                    ..TerminalDelta::default()
                }),
            },
        });
        host_tx.send_blocking(encode_line(&delta).unwrap()).unwrap();
        for client in &clients {
            assert_eq!(recv_msg(client), delta);
        }
    }

    #[test]
    fn refused_subscription_does_not_receive_another_clients_broadcasts() {
        use tcode_protocol::{
            ClientMessage, ClientPayload, Command, CommandResponse, EventEnvelope, HostMessage,
            ProtocolError, ServerEvent, Subscription, Topic,
        };

        let (mux, host_rx, host_tx) = mux_setup();
        let (one, two) = (net(&mux, Principal::Full), net(&mux, Principal::Full));
        let topic = Topic::SessionEvents {
            session_id: "private".into(),
        };
        for (client, result) in [
            (&one, Ok(CommandResponse::Unit)),
            (&two, Err(ProtocolError::out_of_scope("private thread"))),
        ] {
            let msg = ClientMessage {
                id: 1,
                key: None,
                principal: None,
                payload: ClientPayload::Subscribe(Subscription {
                    known_index: None,
                    topic: topic.clone(),
                    after: None,
                }),
                group: None,
                reach: None,
            };
            client
                .to_host
                .send_blocking(encode_line(&msg).unwrap())
                .unwrap();
            let req =
                tcode_protocol::decode_client_line(&host_rx.recv_blocking().unwrap().line).unwrap();
            send_ack(&host_tx, req.id, result.clone());
            assert_eq!(recv_msg(client), HostMessage::Ack { id: 1, result });
        }
        let broadcast = HostMessage::Event(EventEnvelope {
            request_id: None,
            topic,
            event: ServerEvent::SessionSnapshot {
                from: 0,
                end: 0,
                records: vec![],
                total: 0,
                total_turns: 0,
                truncated: false,
            },
        });
        host_tx
            .send_blocking(encode_line(&broadcast).unwrap())
            .unwrap();
        assert_eq!(recv_msg(&one), broadcast);
        let msg = ClientMessage {
            id: 2,
            key: None,
            principal: None,
            payload: ClientPayload::Command(Command::CycleProjectSort),
            group: None,
            reach: None,
        };
        two.to_host
            .send_blocking(encode_line(&msg).unwrap())
            .unwrap();
        let req =
            tcode_protocol::decode_client_line(&host_rx.recv_blocking().unwrap().line).unwrap();
        send_ack(&host_tx, req.id, Ok(CommandResponse::Unit));
        assert_eq!(
            recv_msg(&two),
            HostMessage::Ack {
                id: 2,
                result: Ok(CommandResponse::Unit)
            }
        );
        assert!(two.from_host.try_recv().is_err());
    }

    #[test]
    fn a_request_reaches_only_the_groups_its_sender_shares_and_never_what_it_claims() {
        let (mux, host_rx, _host_tx) = mux_setup();
        let shared = Reach::Within(vec!["home".into(), "work".into()]);
        for (reach, named, expected) in [
            (Reach::Every, Some("home"), serde_json::json!(null)),
            (shared.clone(), Some("work"), serde_json::json!(["work"])),
            (
                shared.clone(),
                Some("other"),
                serde_json::json!(["home", "work"]),
            ),
            (shared, None, serde_json::json!(["home", "work"])),
            (
                Reach::Within(Vec::new()),
                Some("home"),
                serde_json::json!([]),
            ),
            (Reach::Named, Some("home"), serde_json::json!(["home"])),
        ] {
            let client = mux.attach_within(
                Principal::Full,
                tcode_client::attachment::AttachmentPolicy::network(),
                reach.clone(),
            );
            let line = serde_json::json!({
                "id": 1, "group": named, "reach": ["forged"],
                "payload": {"type": "query", "content": {"type": "ping"}}
            });
            client
                .to_host
                .send_blocking(encode_line(&line).unwrap())
                .unwrap();
            let forwarded = next_fwd(&host_rx);
            assert_eq!(forwarded["reach"], expected, "{reach:?} {named:?}");
            assert!(forwarded.get("group").is_none());
        }
    }

    #[test]
    fn colliding_client_ids_route_to_the_owner_without_rewriting_nested_payloads() {
        let local_id = u64::MAX;
        let (mux, host_rx, host_tx) = mux_setup();
        let principals = [
            Principal::Full,
            Principal::Space {
                policy_revision: 0,
                space_id: "space".into(),
                space_name: "Shared".into(),
                project_ids: vec!["project".into()],
                device_id: "device".into(),
                device_name: "Phone".into(),
                policy: tcode_protocol::SpacePolicy::unrestricted(),
            },
        ];
        let clients = principals.clone().map(|p| net(&mux, p));
        let requests = ["index", "providers"].map(|topic| {
            serde_json::json!({
                "id": local_id,
                "principal": {"type": "full"},
                "payload": {
                    "type": "subscribe", "content": {"topic": {"type": topic}},
                    "extension": {"id": 17, "request_id": 23, "text": "nested 文本"},
                },
            })
        });
        for (client, req) in clients.iter().zip(&requests) {
            client
                .to_host
                .send_blocking(encode_line(req).unwrap())
                .unwrap();
        }
        let mut ids = HashMap::new();
        for _ in 0..2 {
            let raw = host_rx.recv_blocking().unwrap().line;
            assert!(raw.ends_with('\n'));
            let mut fwd: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let topic = fwd["payload"]["content"]["topic"]["type"]
                .as_str()
                .unwrap()
                .to_owned();
            ids.insert(topic.clone(), fwd["id"].as_u64().unwrap());
            fwd["id"] = local_id.into();
            let idx = usize::from(topic == "providers");
            assert_eq!(
                fwd["principal"],
                serde_json::to_value(&principals[idx]).unwrap()
            );
            fwd["principal"] = requests[idx]["principal"].clone();
            assert_eq!(fwd, requests[idx]);
        }
        assert_ne!(ids["index"], ids["providers"]);
        for (idx, topic) in ["index", "providers"].into_iter().enumerate().rev() {
            for (kind, id_field) in [("event", "request_id"), ("ack", "id")] {
                let message = serde_json::json!({
                    "type": kind,
                    "content": {
                        id_field: ids[topic], "topic": {"type": topic},
                        "result": {"Ok": {"type": "unit"}},
                        "event": {"type": "index_snapshot", "content": {"sessions": [], "projects": [], "worktree_shared": [], "archived_revision": 0}},
                        "nested": {"id": 123, "request_id": 456, "value": [null, true, "文本"]},
                    },
                });
                host_tx
                    .send_blocking(encode_line(&message).unwrap())
                    .unwrap();
                let raw = clients[idx].from_host.recv_blocking().unwrap();
                assert!(raw.ends_with('\n'));
                let mut reply: serde_json::Value = serde_json::from_str(&raw).unwrap();
                assert_eq!(reply["content"][id_field], local_id);
                reply["content"][id_field] = ids[topic].into();
                assert_eq!(reply, message);
                assert!(clients[1 - idx].from_host.try_recv().is_err());
            }
        }
    }

    #[test]
    fn a_reply_longer_than_the_line_fails_its_request_and_the_connection_stays() {
        let (mux, host_rx, host_tx) = mux_setup();
        let client = net(&mux, Principal::Full);
        let ask = |id: u64| {
            let q = tcode_protocol::ClientMessage {
                id,
                key: None,
                payload: tcode_protocol::ClientPayload::Query(tcode_protocol::Query::Ping),
                principal: None,
                group: None,
                reach: None,
            };
            client
                .to_host
                .send_blocking(encode_line(&q).unwrap())
                .unwrap();
            next_fwd(&host_rx)["id"].as_u64().unwrap()
        };
        let answer = |id: u64, response: tcode_protocol::QueryResponse| {
            let reply = tcode_protocol::HostMessage::QueryResult {
                id,
                result: Ok(response),
            };
            host_tx.send_blocking(encode_line(&reply).unwrap()).unwrap();
            recv_msg(&client)
        };
        let routed = ask(1);
        let tcode_protocol::HostMessage::QueryResult { id, result } = answer(
            routed,
            tcode_protocol::QueryResponse::FileBytes(vec![0; tcode_protocol::MAX_LINE_BYTES]),
        ) else {
            panic!("not a query result");
        };
        assert_eq!(
            (id, result.unwrap_err().code.as_str()),
            (1, "reply_too_large")
        );
        let routed = ask(2);
        assert_eq!(
            answer(routed, tcode_protocol::QueryResponse::Pong),
            tcode_protocol::HostMessage::QueryResult {
                id: 2,
                result: Ok(tcode_protocol::QueryResponse::Pong)
            }
        );
    }

    fn ask_ping(client: &Connection, host_rx: &HostRx, id: u64) -> u64 {
        let ping = serde_json::json!({"id": id, "payload": {"type": "query", "content": {"type": "ping"}}});
        client
            .to_host
            .send_blocking(encode_line(&ping).unwrap())
            .unwrap();
        loop {
            let forwarded = next_fwd(host_rx);
            if forwarded["payload"]["type"] == "query" {
                return forwarded["id"].as_u64().unwrap();
            }
        }
    }

    fn answer(
        host_tx: &async_channel::Sender<String>,
        id: u64,
        response: tcode_protocol::QueryResponse,
    ) {
        let reply = tcode_protocol::HostMessage::QueryResult {
            id,
            result: Ok(response),
        };
        host_tx.send_blocking(encode_line(&reply).unwrap()).unwrap();
    }

    fn subscribed(
        mux: &HostMux,
        host_rx: &HostRx,
        host_tx: &async_channel::Sender<String>,
        peer_protocol: u32,
        topic: &serde_json::Value,
    ) -> Connection {
        let client = mux.attach(
            Principal::Full,
            tcode_client::attachment::AttachmentPolicy::network().for_peer(peer_protocol),
        );
        send_sub(&client, "subscribe", 1, topic);
        send_ack(
            host_tx,
            next_fwd(host_rx)["id"].as_u64().unwrap(),
            Ok(tcode_protocol::CommandResponse::Unit),
        );
        assert!(matches!(
            recv_msg(&client),
            tcode_protocol::HostMessage::Ack { result: Ok(_), .. }
        ));
        client
    }

    fn flood(
        mux: &HostMux,
        host_rx: &HostRx,
        host_tx: &async_channel::Sender<String>,
        topic: &serde_json::Value,
    ) {
        let event = serde_json::json!({"type": "event", "content": {
            "topic": topic,
            "event": {"type": "index_remove_session", "content": {"session_id": "gone"}},
        }});
        let line = encode_line(&event).unwrap();
        let other = net(mux, Principal::Full);
        let others = ask_ping(&other, host_rx, 1);
        for _ in 0..2048 {
            host_tx.send_blocking(line.clone()).unwrap();
        }
        answer(host_tx, others, tcode_protocol::QueryResponse::Pong);
        assert!(matches!(
            recv_msg(&other),
            tcode_protocol::HostMessage::QueryResult { result: Ok(_), .. }
        ));
    }

    #[test]
    fn a_device_that_falls_behind_subscribes_again_on_the_same_connection() {
        let (mux, host_rx, host_tx) = mux_setup();
        let topic = serde_json::json!({"type": "index"});
        let client = subscribed(
            &mux,
            &host_rx,
            &host_tx,
            tcode_client::attachment::RESUBSCRIBE_SINCE,
            &topic,
        );
        flood(&mux, &host_rx, &host_tx, &topic);
        let mut events = 0;
        while recv_msg(&client) != tcode_protocol::HostMessage::Resubscribe {
            events += 1;
        }
        assert!(events < 2048, "the queued events were given up");
        let released = next_fwd(&host_rx);
        assert_eq!(
            (
                &released["payload"]["type"],
                &released["payload"]["content"]["topic"]
            ),
            (&serde_json::json!("unsubscribe"), &topic)
        );
        let routed = ask_ping(&client, &host_rx, 2);
        answer(&host_tx, routed, tcode_protocol::QueryResponse::Pong);
        assert_eq!(
            recv_msg(&client),
            tcode_protocol::HostMessage::QueryResult {
                id: 2,
                result: Ok(tcode_protocol::QueryResponse::Pong)
            }
        );
    }

    #[test]
    fn a_device_too_old_to_subscribe_again_is_disconnected_when_it_falls_behind() {
        let (mux, host_rx, host_tx) = mux_setup();
        let topic = serde_json::json!({"type": "index"});
        let client = subscribed(
            &mux,
            &host_rx,
            &host_tx,
            tcode_client::attachment::RESUBSCRIBE_SINCE - 1,
            &topic,
        );
        flood(&mux, &host_rx, &host_tx, &topic);
        while let Ok(line) = client.from_host.recv_blocking() {
            assert!(matches!(
                tcode_protocol::decode_host_line(&line),
                Ok(tcode_protocol::HostMessage::Event(_))
            ));
        }
    }

    #[test]
    fn an_event_longer_than_the_line_arrives_as_unreadable_and_the_connection_stays() {
        let (mux, host_rx, host_tx) = mux_setup();
        let topic = serde_json::json!({"type": "index"});
        let client = subscribed(&mux, &host_rx, &host_tx, 0, &topic);
        let event = serde_json::json!({"type": "event", "content": {
            "topic": topic,
            "event": {"type": "rewind_prefill", "content": {
                "session_id": "s",
                "client_id": "c",
                "text": "x".repeat(tcode_protocol::MAX_LINE_BYTES),
            }},
        }});
        host_tx.send_blocking(encode_line(&event).unwrap()).unwrap();
        let tcode_protocol::HostMessage::Event(envelope) = recv_msg(&client) else {
            panic!("not an event");
        };
        let tcode_protocol::ServerEvent::Unreadable(error) = envelope.event else {
            panic!("not unreadable");
        };
        assert_eq!(
            (envelope.topic, error.code.as_str()),
            (
                tcode_protocol::Topic::Index,
                tcode_protocol::ProtocolError::EVENT_TOO_LARGE
            )
        );
        let routed = ask_ping(&client, &host_rx, 2);
        answer(&host_tx, routed, tcode_protocol::QueryResponse::Pong);
        assert!(matches!(
            recv_msg(&client),
            tcode_protocol::HostMessage::QueryResult {
                id: 2,
                result: Ok(_)
            }
        ));
    }

    #[test]
    fn replies_past_what_the_machine_holds_for_a_device_fail_only_themselves() {
        let (mux, host_rx, host_tx) = mux_setup();
        let (client, other) = (net(&mux, Principal::Full), net(&mux, Principal::Full));
        let asked = (1..=5)
            .map(|id| ask_ping(&client, &host_rx, id))
            .collect::<Vec<_>>();
        let last = ask_ping(&client, &host_rx, 6);
        let others = ask_ping(&other, &host_rx, 1);
        for routed in asked {
            answer(
                &host_tx,
                routed,
                tcode_protocol::QueryResponse::FileBytes(vec![0; 7 * 1024 * 1024]),
            );
        }
        answer(&host_tx, last, tcode_protocol::QueryResponse::Pong);
        answer(&host_tx, others, tcode_protocol::QueryResponse::Pong);
        assert!(matches!(
            recv_msg(&other),
            tcode_protocol::HostMessage::QueryResult { result: Ok(_), .. }
        ));
        let mut refused = 0;
        for expected in 1..=6 {
            let tcode_protocol::HostMessage::QueryResult { id, result } = recv_msg(&client) else {
                panic!("not a query result");
            };
            assert_eq!(id, expected);
            match result {
                Ok(_) => {}
                Err(error) => {
                    assert_eq!(error.code, tcode_protocol::ProtocolError::REPLIES_WAITING);
                    refused += 1;
                }
            }
        }
        assert!((1..5).contains(&refused));
    }
}

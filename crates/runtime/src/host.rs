use std::future::Future;

use tcode_protocol::{
    EventEnvelope, HostMessage, Principal, RuntimeNotification, ServerEvent, Topic, encode_line,
};

use crate::app::AppState;

#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)] // The internal host queue stays directly typed.
pub enum HostEvent {
    Runtime(RuntimeNotification),
    Domain(EventEnvelope),
}

pub(crate) type HostFn = Box<dyn FnOnce(&mut AppState, &mut HostCx) + Send + 'static>;

pub type HostTask<T> = smol::Task<T>;

type CompletedCommands = std::collections::HashMap<
    String,
    std::collections::VecDeque<(
        String,
        Result<tcode_protocol::CommandResponse, tcode_protocol::ProtocolError>,
    )>,
>;

#[derive(Clone)]
pub struct HostCx {
    mailbox: smol::channel::Sender<HostFn>,
    events: smol::channel::Sender<String>,
    pub(crate) principal: Principal,
    pub(crate) author: Option<tcode_core::session::Author>,
    pub(crate) space: Option<String>,
    pub(crate) reach: Option<tcode_core::control::Reach>,
    pub(crate) origin: Option<tcode_core::session::MessageOrigin>,
    pub(crate) sender: Option<tcode_core::session::ThreadRef>,
    pub(crate) delivery: Option<tcode_core::session::MessageDelivery>,
    pub(crate) delivery_key: Option<String>,
    pub(crate) completed: std::sync::Arc<std::sync::Mutex<CompletedCommands>>,
    clock: crate::clock::HostClock,
}

impl HostCx {
    pub(crate) fn new(
        mailbox: smol::channel::Sender<HostFn>,
        events: smol::channel::Sender<String>,
        clock: crate::clock::HostClock,
    ) -> Self {
        Self {
            mailbox,
            events,
            clock,
            completed: Default::default(),
            delivery_key: None,
            principal: Principal::Full,
            author: None,
            space: None,
            reach: None,
            origin: None,
            sender: None,
            delivery: None,
        }
    }

    pub(crate) fn act_for_nobody(&mut self) {
        self.principal = Principal::Full;
        self.author = None;
        self.space = None;
        self.reach = None;
        self.origin = None;
    }

    pub fn clock(&self) -> &crate::clock::HostClock {
        &self.clock
    }

    pub fn emit(&mut self, event: HostEvent) {
        let envelope = match event {
            HostEvent::Domain(envelope) => envelope,
            HostEvent::Runtime(notification) => EventEnvelope {
                request_id: None,
                topic: Topic::RuntimeEvents,
                event: ServerEvent::Runtime(notification),
            },
        };
        self.send_message(HostMessage::Event(envelope));
    }

    pub(crate) fn emit_domain(&mut self, topic: Topic, event: ServerEvent) {
        self.emit(HostEvent::Domain(EventEnvelope {
            request_id: None,
            topic,
            event,
        }));
    }

    pub(crate) fn send_message(&self, message: HostMessage) {
        let line = match encode_line(&message) {
            Ok(line) => line,
            Err(error) => {
                log::error!("failed to encode host protocol message: {}", error.message);
                return;
            }
        };
        let _ = self.events.try_send(line);
    }

    pub fn spawn_background<T: Send + 'static>(
        &self,
        fut: impl Future<Output = T> + Send + 'static,
    ) -> HostTask<T> {
        smol::spawn(fut)
    }

    #[allow(clippy::disallowed_methods)]
    pub fn unblock<R, F>(&self, f: F) -> HostTask<R>
    where
        R: Send + 'static,
        F: FnOnce() -> R + Send + 'static,
    {
        self.spawn_background(smol::unblock(f))
    }

    pub fn enqueue(&self, f: impl FnOnce(&mut AppState, &mut HostCx) + Send + 'static) {
        let _ = self.mailbox.try_send(Box::new(f));
    }

    pub(crate) async fn enqueue_and_wait<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut AppState, &mut HostCx) -> R + Send + 'static,
    ) -> Result<R, ()> {
        let (sender, receiver) = smol::channel::bounded(1);
        self.mailbox
            .send(Box::new(move |state, cx| {
                let _ = sender.try_send(f(state, cx));
            }))
            .await
            .map_err(|_| ())?;
        receiver.recv().await.map_err(|_| ())
    }

    pub fn spawn_detached(&self, fut: impl Future<Output = ()> + Send + 'static) {
        self.spawn_background(fut).detach();
    }

    pub(crate) fn ready<T: Send + 'static>(&self, value: T) -> HostTask<T> {
        self.spawn_background(async move { value })
    }

    pub(crate) fn unblock_then<T, F, G>(&self, work: F, apply: G)
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
        G: FnOnce(&mut AppState, T, &mut HostCx) + Send + 'static,
    {
        let host = self.clone();
        self.spawn_detached(async move {
            let result = host.unblock(work).await;
            host.enqueue(move |state, cx| apply(state, result, cx));
        });
    }

    pub(crate) async fn enqueue_or_closed<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut AppState, &mut HostCx) -> R + Send + 'static,
        message: &str,
    ) -> Result<R, tcode_protocol::ProtocolError> {
        self.enqueue_and_wait(f)
            .await
            .map_err(|()| tcode_protocol::ProtocolError::new("transport_closed", message))
    }
}

pub(crate) async fn await_barrier(
    rx: smol::channel::Receiver<Result<(), String>>,
    closed: &str,
) -> Result<(), String> {
    match rx.recv().await {
        Ok(res) => res,
        Err(_) => Err(closed.to_owned()),
    }
}

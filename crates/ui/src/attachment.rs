use crate::ui_prelude::*;
use std::rc::Rc;

use crate::session::Task;
use tcode_client::HostLink;
use tcode_client::host::{ClientHost, FileFailure, LOCAL_OUTBOX, Transport, WorkspaceScope};
use tcode_client::pairing::PairedHost;

use crate::store::{HostKey, WorkspaceAttachment, WorkspaceStore};

pub type LocalTransport = Rc<dyn Fn(&mut ClientUi) -> Result<Transport, String>>;

struct AttachmentRuntime {
    link: HostLink,
    finished: async_channel::Receiver<()>,
    tasks: Vec<Task<()>>,
}

impl AttachmentRuntime {
    fn start_link(
        link: HostLink,
        states: async_channel::Receiver<tcode_client::ConnectionState>,
        _cx: &mut ClientUi,
    ) -> Self {
        let (finished, pump_finished) = async_channel::bounded(1);
        let pump = link.clone();
        let state_link = link.clone();
        Self {
            finished: pump_finished,
            tasks: vec![
                crate::session::background(async move {
                    pump.pump().await;
                    let _ = finished.try_send(());
                }),
                crate::session::background(async move {
                    while let Ok(state) = states.recv().await {
                        state_link.set_connection_state(state);
                    }
                }),
            ],
            link,
        }
    }

    fn close(self, _cx: &mut ClientUi) -> async_channel::Receiver<bool> {
        self.link.close();
        let (done, observed) = async_channel::bounded(1);
        let finished = self.finished;
        let tasks = self.tasks;
        crate::session::background(async move {
            let completed = finished.recv().await.is_ok();
            if !completed {
                log::error!("a detached host link pump was dropped before it finished");
            }
            drop(tasks);
            let _ = done.try_send(completed);
        })
        .detach();
        observed
    }
}

pub struct Attachment {
    pub target: AttachmentTarget,
    pub store: Model<WorkspaceStore>,
    runtime: AttachmentRuntime,
}

impl Attachment {
    pub fn open(
        target: AttachmentTarget,
        local: Option<Transport>,
        client: Rc<dyn ClientHost>,
        cx: &mut ClientUi,
    ) -> Result<Option<Self>, String> {
        let networked = match (&target, &local) {
            (AttachmentTarget::Local, Some(local)) => local.current_host.is_some(),
            _ => true,
        };
        let (transport, identity) = match &target {
            AttachmentTarget::Local => match local {
                Some(local) => (local, WorkspaceAttachment::Local),
                None => return Ok(None),
            },
            AttachmentTarget::Remote(host) => (
                client.connect(host),
                WorkspaceAttachment::Remote {
                    host_id: host.host_id.clone(),
                    host_name: host.title().to_owned(),
                },
            ),
        };
        let storage = match &target {
            AttachmentTarget::Remote(host) => client.outbox_storage(&host.host_id),
            AttachmentTarget::Local => client.outbox_storage(LOCAL_OUTBOX),
        };
        let link = if networked {
            HostLink::new_remote(transport.to_host, transport.from_host, transport.originals)
        } else {
            HostLink::new_local(transport.to_host, transport.from_host, transport.originals)
        };
        let mut unreadable_writes = 0;
        if let Some(storage) = storage {
            if networked {
                link.set_connection_state(tcode_client::ConnectionState::Reconnecting {
                    attempt: 1,
                    reason: None,
                });
            }
            match link.restore_outbox(storage) {
                Ok(set_aside) => unreadable_writes = set_aside,
                Err(error) => {
                    link.close();
                    return Err(error.message);
                }
            }
        }
        let store = cx.model(|cx| {
            WorkspaceStore::new_attached(
                link.clone(),
                identity,
                Some(client),
                transport.current_host,
                cx,
            )
        });
        if unreadable_writes > 0 {
            let store = store.downgrade();
            cx.defer(move |cx| {
                let _ = store.update(cx, |_, cx| {
                    cx.emit(tcode_protocol::RuntimeNotification::Error(
                        tcode_protocol::RuntimeError::External(crate::i18n::counted(
                            "errors.outbox_set_aside_one",
                            "errors.outbox_set_aside",
                            unreadable_writes,
                        )),
                    ));
                });
            });
        }
        let runtime = AttachmentRuntime::start_link(link, transport.state, cx);
        Ok(Some(Self {
            target,
            store,
            runtime,
        }))
    }

    pub fn link(&self) -> HostLink {
        self.runtime.link.clone()
    }

    pub fn close(self, cx: &mut ClientUi) -> async_channel::Receiver<bool> {
        self.store.update(cx, |store, cx| store.detach(cx));
        self.runtime.close(cx)
    }
}

pub fn same_target(left: &AttachmentTarget, right: &AttachmentTarget) -> bool {
    match (left, right) {
        (AttachmentTarget::Local, AttachmentTarget::Local) => true,
        (AttachmentTarget::Remote(left), AttachmentTarget::Remote(right)) => {
            left.host_id == right.host_id && left.space_id == right.space_id
        }
        _ => false,
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use crate::test_frames::Driver;
    use tcode_protocol::{
        ClientPayload, Command, EventEnvelope, HostMessage, IndexSnapshot, ServerEvent, Topic,
        decode_client_line, encode_line,
    };

    use super::*;

    fn index_event() -> String {
        encode_line(&HostMessage::Event(EventEnvelope {
            request_id: None,
            topic: Topic::Index,
            event: ServerEvent::IndexSnapshot(IndexSnapshot {
                summary: Default::default(),
                sessions: Vec::new(),
                projects: Vec::new(),
            }),
        }))
        .unwrap()
    }

    fn transport(
        to_host: async_channel::Sender<String>,
        from_host: async_channel::Receiver<String>,
    ) -> Transport {
        let (_, state) = async_channel::unbounded();
        Transport {
            originals: None,
            to_host: to_host.into(),
            from_host,
            state,
            current_host: None,
        }
    }

    #[test]
    fn closing_an_attachment_finishes_its_pump_without_shutting_down_the_host() {
        let cx = &mut crate::test_frames::Driver::new();
        let (to_host, outgoing) = async_channel::unbounded();
        let (incoming, from_host) = async_channel::unbounded();
        let attachment = cx.with_client(|cx| {
            crate::test_client::init(cx);
            let client = cx.global::<ClientAttachment>().host();
            Attachment::open(
                AttachmentTarget::Local,
                Some(transport(to_host, from_host)),
                client,
                cx,
            )
            .expect("the outbox is readable")
            .expect("local attachment")
        });
        cx.flush();

        let finished = cx.with_client(|cx| attachment.close(cx));
        cx.flush();
        assert_eq!(
            finished.try_recv().ok(),
            Some(true),
            "pump must finish after transport close"
        );
        assert!(
            incoming.try_send(index_event()).is_err(),
            "a detached transport must reject late host events"
        );

        let mut lines = Vec::new();
        while let Ok(line) = outgoing.try_recv() {
            lines.push(line);
        }
        assert!(!lines.is_empty());
        assert!(lines.into_iter().all(|line| {
            !matches!(
                decode_client_line(&line).unwrap().payload,
                ClientPayload::Command(Command::ShutdownAllAndFlush)
            )
        }));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachmentTarget {
    Local,
    Remote(Box<PairedHost>),
}

impl AttachmentTarget {
    pub fn key(&self) -> HostKey {
        match self {
            Self::Local => HostKey::Local,
            Self::Remote(host) => HostKey::Remote(host.host_id.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostRequest {
    Open(AttachmentTarget),
    Paired(Box<PairedHost>),
    Scope(WorkspaceScope),
    Machine(Option<HostKey>),
    Hide { host_id: String, hidden: bool },
}

pub type RequestHost = Rc<dyn Fn(HostRequest, &mut Surface, &mut ClientUi)>;

pub struct ClientAttachment {
    host: Rc<dyn ClientHost>,
    local: bool,
    request: RequestHost,
}

impl ClientAttachment {
    pub fn new(
        host: Rc<dyn ClientHost>,
        local: bool,
        request: impl Fn(HostRequest, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        Self {
            host,
            local,
            request: Rc::new(request),
        }
    }

    pub fn can_attach_local(&self) -> bool {
        self.local
    }

    pub fn host(&self) -> Rc<dyn ClientHost> {
        self.host.clone()
    }

    pub fn requester(&self) -> RequestHost {
        self.request.clone()
    }

    pub fn save_host(&self, host: PairedHost) -> Result<(), FileFailure> {
        self.host.remember_host(host)
    }

    pub fn remove_host(&self, host_id: &str) -> Result<(), FileFailure> {
        self.host.remove_host(host_id)
    }
}

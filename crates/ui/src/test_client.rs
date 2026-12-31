use crate::ui_prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::net::IpAddr;
use std::rc::Rc;
use std::sync::Arc;

use agent::ProviderKind;
use gpui::{Task, TestAppContext, VisualTestContext};
use tcode_client::{
    ConnectionState, HostLink,
    host::{
        ClientHost, ClientPreferences, DroppedFiles, FileFailure, FileSaver, HostFuture,
        PickedEntry, PickedFile, Transport,
    },
    outbox::Storage,
    pairing::{HostGroup, HostsChange, PairError, PairInvite, PairedHost},
    speech::SpeechRecognizer,
};
use tcode_core::{
    project::{Project, SessionMeta},
    settings::Settings,
};
use tcode_protocol::{
    ClientMessage, ClientPayload, Command, CommandResponse, HostingState, ProtocolError, Query,
    QueryResponse, ServerEvent, SessionStatus, SpaceInfo, SpacePolicy, Topic, decode_client_line,
    encode_line,
};
use tcode_runtime::pipe::{HostServices, SpawnedHost, spawn_host};
use tcode_services::store::SessionStore;

use crate::store::{WorkspaceAttachment, WorkspaceStore};

type PairFn = Box<dyn Fn(PairInvite, Option<IpAddr>) -> Result<PairedHost, PairError>>;

pub(crate) struct TestHost {
    pub name: String,
    pub id: String,
    pub platform: Option<String>,
    pub supports_qr: bool,
    pub expect_host_id: Option<String>,
    pub speech: Option<Rc<dyn SpeechRecognizer>>,
    pub model_speech: Option<tcode_client::speech::ModelSpeech>,
    pub recorder: Option<Rc<dyn tcode_client::speech::VoiceRecorder>>,
    pub outbox: Option<Arc<dyn Storage>>,
    pub drops: Option<async_channel::Receiver<DroppedFiles>>,
    pub media: Option<async_channel::Receiver<Vec<PickedEntry>>>,
    pub photos: Option<async_channel::Sender<PickedFile>>,
    pub files: Option<Rc<dyn FileSaver>>,
    pub hosts: RefCell<Vec<PairedHost>>,
    pub machine: RefCell<(Option<String>, Vec<tcode_client::host::LocalGroup>)>,
    pub preferences: RefCell<ClientPreferences>,
    pub last_host_id: RefCell<Option<String>>,
    pub transports: RefCell<HashMap<String, Vec<Transport>>>,
    pub fallback_transports: RefCell<Vec<Transport>>,
    pub pairs: RefCell<Option<PairedHost>>,
    pub pair_fn: Option<PairFn>,
    pub pair_error: Option<&'static str>,
    pub watchers: RefCell<Vec<async_channel::Sender<()>>>,
    pub latest_tcode: Option<&'static str>,
    pub launch_at_login: Option<std::sync::Arc<dyn tcode_client::host::LaunchAtLogin>>,
    pub update_requests: RefCell<Vec<(String, tcode_protocol::UpdateRequest)>>,
    pub update_reply: tcode_protocol::UpdateReply,
}

pub(crate) struct PhoneFiles {
    pub scratch: std::path::PathBuf,
    pub kept: async_channel::Sender<(String, Vec<u8>)>,
}

impl PhoneFiles {
    pub(crate) fn attach(
        cx: &mut App,
    ) -> (
        std::path::PathBuf,
        async_channel::Receiver<(String, Vec<u8>)>,
    ) {
        let scratch = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let (kept, received) = async_channel::unbounded();
        let files = PhoneFiles {
            scratch: scratch.clone(),
            kept,
        };
        attach(
            Rc::new(TestHost {
                files: Some(Rc::new(files)),
                ..Default::default()
            }),
            false,
            cx,
        );
        (scratch, received)
    }
}

impl FileSaver for PhoneFiles {
    fn scratch(&self) -> std::path::PathBuf {
        self.scratch.clone()
    }
    fn save(
        &self,
        file: &std::path::Path,
    ) -> HostFuture<'static, Result<bool, tcode_client::host::DeviceFailure>> {
        let name = file.file_name().expect("a named file").to_string_lossy();
        let bytes = std::fs::read(file).expect("the file is whole when it is handed over");
        self.kept
            .try_send((name.into_owned(), bytes))
            .expect("the test reads the files");
        Box::pin(async { Ok(true) })
    }
}

struct KnownRelease(&'static str);

impl tcode_client::host::AppUpdate for KnownRelease {
    fn status(&self) -> tcode_protocol::TcodeUpdateStatus {
        tcode_protocol::TcodeUpdateStatus {
            latest: Some(self.0.into()),
            ..Default::default()
        }
    }
    fn changes(&self) -> async_channel::Receiver<()> {
        async_channel::bounded(1).1
    }
}

impl Default for TestHost {
    fn default() -> Self {
        Self {
            name: "Desktop".into(),
            id: "desktop".into(),
            platform: None,
            supports_qr: false,
            expect_host_id: None,
            speech: None,
            model_speech: None,
            recorder: None,
            outbox: None,
            drops: None,
            media: None,
            photos: None,
            files: None,
            hosts: RefCell::new(Vec::new()),
            machine: Default::default(),
            preferences: RefCell::new(ClientPreferences::default()),
            last_host_id: RefCell::new(None),
            transports: RefCell::new(HashMap::new()),
            fallback_transports: RefCell::new(Vec::new()),
            pairs: RefCell::new(None),
            pair_fn: None,
            pair_error: None,
            watchers: RefCell::new(Vec::new()),
            latest_tcode: None,
            launch_at_login: None,
            update_requests: RefCell::new(Vec::new()),
            update_reply: Default::default(),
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

    pub(crate) fn save_hosts(&self, hosts: Vec<PairedHost>) {
        *self.hosts.borrow_mut() = hosts;
        for watcher in self.watchers.borrow().iter() {
            let _ = watcher.try_send(());
        }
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
    fn launch_at_login(&self) -> Option<std::sync::Arc<dyn tcode_client::host::LaunchAtLogin>> {
        self.launch_at_login.clone()
    }
    fn app_update(&self) -> Option<Rc<dyn tcode_client::host::AppUpdate>> {
        let latest = self.latest_tcode?;
        Some(Rc::new(KnownRelease(latest)))
    }
    fn request_update(
        &self,
        host: &PairedHost,
        request: tcode_protocol::UpdateRequest,
    ) -> HostFuture<'static, Result<tcode_protocol::UpdateReply, tcode_client::ConnectionFailure>>
    {
        self.update_requests
            .borrow_mut()
            .push((host.host_id.clone(), request));
        let reply = self.update_reply.clone();
        Box::pin(async move { Ok(reply) })
    }
    fn speech_recognizer(&self) -> Option<Rc<dyn SpeechRecognizer>> {
        self.speech.clone()
    }
    fn model_speech(&self, _: &HostLink) -> Option<tcode_client::speech::ModelSpeech> {
        self.model_speech.clone()
    }
    fn voice_recorder(&self) -> Option<Rc<dyn tcode_client::speech::VoiceRecorder>> {
        self.recorder.clone()
    }
    fn outbox_storage(&self, _: &str) -> Option<Arc<dyn Storage>> {
        self.outbox.clone()
    }
    fn dropped_files(&self) -> Option<async_channel::Receiver<DroppedFiles>> {
        self.drops.clone()
    }
    fn supports_media_picker(&self) -> bool {
        self.media.is_some()
    }
    fn pick_media(
        &self,
    ) -> HostFuture<'_, Result<Vec<PickedEntry>, tcode_client::host::DeviceFailure>> {
        let media = self.media.as_ref().expect("a media picker");
        Box::pin(async move {
            Ok(media
                .recv()
                .await
                .expect("the picker returns its selection"))
        })
    }
    fn file_saver(&self) -> Option<Rc<dyn FileSaver>> {
        self.files.clone()
    }
    fn supports_image_saving(&self) -> bool {
        self.photos.is_some()
    }
    fn save_image(
        &self,
        name: &str,
        mime: &str,
        bytes: &[u8],
    ) -> HostFuture<'static, Result<(), tcode_client::host::DeviceFailure>> {
        let photos = self.photos.clone().expect("a photo library");
        let image = PickedFile {
            name: name.into(),
            mime: mime.into(),
            bytes: bytes.into(),
        };
        Box::pin(async move {
            photos.try_send(image).expect("the test reads the photos");
            Ok(())
        })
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
    fn change_hosts(&self, change: HostsChange) -> Result<(), FileFailure> {
        let mut hosts = self.load_hosts()?;
        change.apply(&mut hosts);
        self.save_hosts(hosts);
        Ok(())
    }
    fn saved_hosts_changes(&self) -> Option<async_channel::Receiver<()>> {
        let (watcher, changes) = async_channel::unbounded();
        self.watchers.borrow_mut().push(watcher);
        Some(changes)
    }
    fn local_machine_id(&self) -> Result<Option<String>, FileFailure> {
        Ok(self.machine.borrow().0.clone())
    }
    fn local_machine_groups(&self) -> Result<Vec<tcode_client::host::LocalGroup>, FileFailure> {
        Ok(self.machine.borrow().1.clone())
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

#[derive(Default)]
pub(crate) struct Recognizer {
    pub(crate) events:
        std::cell::RefCell<Option<async_channel::Sender<tcode_client::speech::SpeechEvent>>>,
    pub(crate) finished: std::rc::Rc<std::cell::Cell<bool>>,
}

struct Listening(std::rc::Rc<std::cell::Cell<bool>>);

impl tcode_client::speech::SpeechSession for Listening {
    fn finish(&mut self) {
        self.0.set(true);
    }
}

impl tcode_client::speech::SpeechRecognizer for Recognizer {
    fn availability(&self, _: &str) -> Result<(), tcode_client::speech::Unavailable> {
        Ok(())
    }
    fn start(
        &self,
        _: &str,
        events: async_channel::Sender<tcode_client::speech::SpeechEvent>,
    ) -> Result<Box<dyn tcode_client::speech::SpeechSession>, tcode_client::speech::SpeechError>
    {
        *self.events.borrow_mut() = Some(events);
        Ok(Box::new(Listening(self.finished.clone())))
    }
}

#[derive(Default)]
pub(crate) struct Recorder {
    pub(crate) events:
        std::cell::RefCell<Option<async_channel::Sender<tcode_client::speech::SpeechEvent>>>,
    pub(crate) stopped: std::rc::Rc<std::cell::Cell<bool>>,
}

impl tcode_client::speech::VoiceRecorder for Recorder {
    fn availability(&self) -> Result<(), tcode_client::speech::Unavailable> {
        Ok(())
    }
    fn start(
        &self,
        _: u64,
        events: async_channel::Sender<tcode_client::speech::SpeechEvent>,
    ) -> Result<Box<dyn tcode_client::speech::SpeechSession>, tcode_client::speech::SpeechError>
    {
        *self.events.borrow_mut() = Some(events);
        Ok(Box::new(Listening(self.stopped.clone())))
    }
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
        groups: Vec::new(),
        paired: true,
        departures: Vec::new(),
        label: None,
        icon: None,
        version: None,
        space_id: None,
        space_name: None,
    }
}

pub(crate) fn host_group(id: &str) -> HostGroup {
    HostGroup {
        id: id.into(),
        name: "Home".into(),
        direct: false,
        hidden: None,
        removals: None,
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

fn push_request_event(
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
    attachment: WorkspaceAttachment,
    cx: &mut TestAppContext,
) -> (
    Entity<WorkspaceStore>,
    async_channel::Receiver<String>,
    async_channel::Sender<String>,
    HostLink,
) {
    cx.update(init);
    let (to_host, outgoing) = async_channel::unbounded();
    let (incoming, from_host) = async_channel::unbounded();
    let link = link_to(&attachment, to_host, from_host);
    let store = cx.new(|cx| WorkspaceStore::new_attached(link.clone(), attachment, None, None, cx));
    seed_full_scope(&store, &incoming, Vec::new(), cx);
    (store, outgoing, incoming, link)
}

fn unseeded_store(
    attachment: WorkspaceAttachment,
    current_host: Option<tcode_client::host::LiveHost>,
    cx: &mut TestAppContext,
) -> (
    Entity<WorkspaceStore>,
    async_channel::Receiver<String>,
    async_channel::Sender<String>,
    HostLink,
    Task<()>,
) {
    cx.update(init);
    let (to_host, outgoing) = async_channel::unbounded();
    let (incoming, from_host) = async_channel::unbounded();
    let link = link_to(&attachment, to_host, from_host);
    let pump_link = link.clone();
    let pump = cx
        .background_executor
        .spawn(async move { pump_link.pump().await });
    let store =
        cx.new(|cx| WorkspaceStore::new_attached(link.clone(), attachment, None, current_host, cx));
    (store, outgoing, incoming, link, pump)
}

fn link_to(
    attachment: &WorkspaceAttachment,
    to_host: async_channel::Sender<String>,
    from_host: async_channel::Receiver<String>,
) -> HostLink {
    match attachment {
        WorkspaceAttachment::Local => HostLink::new(to_host, from_host),
        WorkspaceAttachment::Remote { .. } => HostLink::new_remote(to_host, from_host, None),
    }
}

pub(crate) fn scripted_store(
    attachment: WorkspaceAttachment,
    cx: &mut TestAppContext,
) -> (
    Entity<WorkspaceStore>,
    async_channel::Receiver<String>,
    async_channel::Sender<String>,
    HostLink,
    Task<()>,
) {
    let (store, outgoing, incoming, link, pump) = unseeded_store(attachment, None, cx);
    seed_full_scope(&store, &incoming, Vec::new(), cx);
    (store, outgoing, incoming, link, pump)
}

pub(crate) struct ScriptedHost {
    pub store: Entity<WorkspaceStore>,
    pub outgoing: async_channel::Receiver<String>,
    pub incoming: async_channel::Sender<String>,
    pub link: HostLink,
    _pump: Option<Task<()>>,
}

impl ScriptedHost {
    pub(crate) fn local(cx: &mut TestAppContext) -> Self {
        let (store, outgoing, incoming, link, pump) =
            scripted_store(WorkspaceAttachment::Local, cx);
        Self {
            store,
            outgoing,
            incoming,
            link,
            _pump: Some(pump),
        }
    }

    pub(crate) fn remote(host_id: &str, name: &str, cx: &mut TestAppContext) -> Self {
        let (store, outgoing, incoming, link, pump) = scripted_store(
            WorkspaceAttachment::Remote {
                host_id: host_id.into(),
                host_name: name.into(),
            },
            cx,
        );
        Self {
            store,
            outgoing,
            incoming,
            link,
            _pump: Some(pump),
        }
    }

    pub(crate) fn remote_at(protocol: u32, cx: &mut TestAppContext) -> Self {
        let machine = PairedHost {
            version: Some(tcode_protocol::BuildVersion::only_protocol(protocol)),
            ..paired_host("machine", "Machine")
        };
        let (store, outgoing, incoming, link, pump) = unseeded_store(
            WorkspaceAttachment::Remote {
                host_id: machine.host_id.clone(),
                host_name: machine.name.clone(),
            },
            Some(tcode_client::host::LiveHost::new(machine)),
            cx,
        );
        seed_full_scope(&store, &incoming, Vec::new(), cx);
        Self {
            store,
            outgoing,
            incoming,
            link,
            _pump: Some(pump),
        }
    }

    pub(crate) fn unseeded(attachment: WorkspaceAttachment, cx: &mut TestAppContext) -> Self {
        let (store, outgoing, incoming, link, pump) = unseeded_store(attachment, None, cx);
        Self {
            store,
            outgoing,
            incoming,
            link,
            _pump: Some(pump),
        }
    }

    pub(crate) fn manual(attachment: WorkspaceAttachment, cx: &mut TestAppContext) -> Self {
        let (store, outgoing, incoming, link) = manual_store(attachment, cx);
        Self {
            store,
            outgoing,
            incoming,
            link,
            _pump: None,
        }
    }

    pub(crate) fn own_page(cx: &mut TestAppContext) -> Self {
        cx.update(init);
        let (to_host, outgoing) = async_channel::unbounded();
        let (incoming, from_host) = async_channel::unbounded();
        let link = HostLink::new_remote(to_host, from_host, None);
        let store = cx.new(|cx| {
            WorkspaceStore::new_attached(link.clone(), WorkspaceAttachment::Local, None, None, cx)
        });
        seed_full_scope(&store, &incoming, Vec::new(), cx);
        Self {
            store,
            outgoing,
            incoming,
            link,
            _pump: None,
        }
    }

    pub(crate) fn manual_unseeded(
        attachment: WorkspaceAttachment,
        cx: &mut TestAppContext,
    ) -> Self {
        cx.update(init);
        let (to_host, outgoing) = async_channel::unbounded();
        let (incoming, from_host) = async_channel::unbounded();
        let link = link_to(&attachment, to_host, from_host);
        let store =
            cx.new(|cx| WorkspaceStore::new_attached(link.clone(), attachment, None, None, cx));
        Self {
            store,
            outgoing,
            incoming,
            link,
            _pump: None,
        }
    }

    pub(crate) fn push(&self, topic: Topic, event: ServerEvent) {
        push_event(&self.incoming, topic, event);
    }

    pub(crate) fn push_req(&self, req_id: u64, topic: Topic, event: ServerEvent) {
        push_request_event(&self.incoming, Some(req_id), topic, event);
    }

    pub(crate) fn seed_settings(&self, settings: Settings) {
        self.push(Topic::Settings, ServerEvent::SettingsSnapshot(settings));
    }

    pub(crate) fn seed_index(&self, projects: Vec<Project>, sessions: Vec<SessionMeta>) {
        self.push(
            Topic::Index,
            tcode_protocol::test_support::index_snapshot(projects, sessions),
        );
    }

    pub(crate) fn seed_status(&self, status: SessionStatus) {
        self.push(
            tcode_protocol::test_support::status_topic(&status.session_id),
            ServerEvent::SessionStatusReplaced(Box::new(status)),
        );
    }

    pub(crate) fn ack(&self, id: u64, result: Result<CommandResponse, ProtocolError>) {
        push_ack(&self.incoming, id, result);
    }

    pub(crate) fn reply_query(&self, id: u64, result: Result<QueryResponse, ProtocolError>) {
        push_query(&self.incoming, id, result);
    }

    pub(crate) fn poll(&self) {
        poll_link(&self.link);
    }

    pub(crate) fn drain_outgoing(&self) -> Vec<ClientMessage> {
        let mut messages = Vec::new();
        while let Ok(line) = self.outgoing.try_recv() {
            messages.push(decode_client_line(&line).unwrap());
        }
        messages
    }

    pub(crate) fn commands(&self) -> Vec<(u64, Command)> {
        self.drain_outgoing()
            .into_iter()
            .filter_map(|msg| match msg.payload {
                ClientPayload::Command(cmd) => Some((msg.id, cmd)),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn queries(&self) -> Vec<(u64, Query)> {
        self.drain_outgoing()
            .into_iter()
            .filter_map(|msg| match msg.payload {
                ClientPayload::Query(query) => Some((msg.id, query)),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn take_command(&self) -> ClientMessage {
        while let Ok(line) = self.outgoing.try_recv() {
            let msg = decode_client_line(&line).unwrap();
            if matches!(msg.payload, ClientPayload::Command(_)) {
                return msg;
            }
        }
        panic!("expected queued host command");
    }
}

pub(crate) fn host_index(
    sessions: Vec<SessionMeta>,
    projects: Vec<Project>,
    mut summary: tcode_protocol::IndexSummary,
) -> (tcode_protocol::IndexSnapshot, Vec<SessionMeta>) {
    use tcode_core::thread_sort::{in_index, in_roster};
    let by_id = |id: &str| sessions.iter().find(|meta| meta.id == id);
    let (carried, outside): (Vec<&SessionMeta>, Vec<&SessionMeta>) =
        sessions.iter().partition(|meta| in_index(meta, by_id));
    let carried: Vec<SessionMeta> = carried.into_iter().cloned().collect();
    let outside: Vec<SessionMeta> = outside.into_iter().cloned().collect();
    for meta in &outside {
        if in_roster(meta)
            && meta.is_settled()
            && let Some(project) = &meta.project_id
        {
            *summary.settled_counts.entry(project.clone()).or_default() += 1;
        }
        if let Some(project) = &meta.project_id {
            let latest = summary
                .outside_updated_at
                .entry(project.clone())
                .or_default();
            *latest = (*latest).max(meta.updated_at);
        }
    }
    (
        tcode_protocol::IndexSnapshot {
            summary,
            sessions: carried,
            projects,
        },
        outside,
    )
}

pub(crate) fn answer_outside_index(
    cx: &mut TestAppContext,
    requests: async_channel::Receiver<String>,
    replies: async_channel::Sender<String>,
    outside: Vec<SessionMeta>,
) -> Task<()> {
    use tcode_core::thread_sort::{in_roster, lead, settled_rank};
    use tcode_protocol::{HostMessage, SessionPage};
    let page = |sessions: Vec<SessionMeta>| SessionPage {
        sessions,
        ..Default::default()
    };
    cx.background_executor.spawn(async move {
        while let Ok(line) = requests.recv().await {
            let message = decode_client_line(&line).unwrap();
            let ClientPayload::Query(query) = message.payload else {
                continue;
            };
            let mut settled: Vec<_> = outside
                .iter()
                .filter(|meta| in_roster(meta) && meta.is_settled())
                .collect();
            settled.sort_by_key(|meta| settled_rank(meta));
            let result = match query {
                Query::SettledSessions {
                    scope,
                    before,
                    limit,
                } => Ok(QueryResponse::SettledSessions(page(
                    settled
                        .into_iter()
                        .filter(|meta| scope.holds(meta.project_id.as_deref()))
                        .filter(|meta| {
                            before.as_ref().is_none_or(|before| {
                                settled_rank(meta) > (std::cmp::Reverse(before.at), &before.id)
                            })
                        })
                        .take(limit as usize)
                        .cloned()
                        .collect(),
                ))),
                Query::FindSettledSessions { query, limit } => {
                    Ok(QueryResponse::SettledSessions(page(
                        settled
                            .into_iter()
                            .filter(|meta| {
                                tcode_core::fuzzy::fuzzy_score(&query, &meta.title).is_some()
                            })
                            .take(limit as usize)
                            .cloned()
                            .collect(),
                    )))
                }
                Query::ThreadFamily { session_id } => {
                    let by_id = |id: &str| outside.iter().find(|meta| meta.id == id);
                    match by_id(&session_id) {
                        Some(meta) => {
                            let family = lead(meta, by_id).id.clone();
                            Ok(QueryResponse::ThreadFamily(page(
                                outside
                                    .iter()
                                    .filter(|meta| lead(meta, by_id).id == family)
                                    .cloned()
                                    .collect(),
                            )))
                        }
                        None => Err(ProtocolError::new(
                            "thread_not_found",
                            format!("no thread {session_id} to read"),
                        )),
                    }
                }
                _ => continue,
            };
            let _ = replies.try_send(
                encode_line(&HostMessage::QueryResult {
                    id: message.id,
                    result,
                })
                .unwrap(),
            );
        }
    })
}

pub(crate) fn seed_full_scope(
    store: &Entity<WorkspaceStore>,
    incoming: &async_channel::Sender<String>,
    deferred: Vec<String>,
    cx: &mut TestAppContext,
) {
    seed_full_scope_reply(store, incoming, 1, deferred, cx);
}

pub(crate) fn seed_full_scope_reply(
    store: &Entity<WorkspaceStore>,
    incoming: &async_channel::Sender<String>,
    request_id: u64,
    deferred: Vec<String>,
    cx: &mut TestAppContext,
) {
    seed_scope_reply(store, incoming, request_id, deferred, false, cx);
}

pub(crate) fn seed_scope_reply(
    store: &Entity<WorkspaceStore>,
    incoming: &async_channel::Sender<String>,
    request_id: u64,
    deferred: Vec<String>,
    view_only: bool,
    cx: &mut TestAppContext,
) {
    push_request_event(
        incoming,
        Some(request_id),
        Topic::Scope,
        ServerEvent::ScopeSnapshot {
            scope: tcode_protocol::Scope::Full,
            host_unix_ms: 0,
            view_only,
            home: None,
        },
    );
    let link = store.read_with(cx, |store, _| store.host_link());
    poll_link(&link);
    cx.run_until_parked();
    for line in deferred {
        incoming.try_send(line).unwrap();
    }
}

pub(crate) fn place_shown_threads(store: &Entity<WorkspaceStore>, cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.subscribe(store, |store, shown: &crate::store::ShowThread, cx| {
            store.update(cx, |store, cx| {
                store.show_alone(shown.session_id.clone(), cx)
            });
        })
        .detach();
    });
}

struct Unpark(std::thread::Thread);

impl std::task::Wake for Unpark {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.unpark();
    }
}

pub(crate) struct LocalHostDriver {
    pub(crate) link: HostLink,
    pub(crate) pump: Option<std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>>,
    waker: std::task::Waker,
}

impl LocalHostDriver {
    pub(crate) fn new(host: &SpawnedHost) -> Self {
        Self::from_link(HostLink::new(host.to_host.clone(), host.from_host.clone()))
    }

    pub(crate) fn from_link(link: HostLink) -> Self {
        let pump_link = link.clone();
        Self {
            link,
            pump: Some(Box::pin(async move { pump_link.pump().await })),
            waker: std::sync::Arc::new(Unpark(std::thread::current())).into(),
        }
    }

    pub(crate) fn attach_local(&self, cx: &mut TestAppContext) -> Entity<WorkspaceStore> {
        cx.new(|cx| {
            WorkspaceStore::new_attached(
                self.link.clone(),
                WorkspaceAttachment::Local,
                None,
                None,
                cx,
            )
        })
    }

    pub(crate) fn workspace(&mut self, cx: &mut TestAppContext) -> Entity<WorkspaceStore> {
        let workspace = self.attach_local(cx);
        place_shown_threads(&workspace, cx);
        self.wait_until(cx, "workspace baseline", |cx| {
            workspace.read_with(cx, |store, _| store.baseline_ready())
        });
        workspace
    }

    pub(crate) fn await_with_events<T>(
        &mut self,
        cx: &mut TestAppContext,
        future: impl std::future::Future<Output = T>,
    ) -> T {
        let mut future = std::pin::pin!(future);
        let waker = self.waker.clone();
        let mut answer = None;
        self.wait_until(cx, "host reply", |_| {
            let mut task_cx = std::task::Context::from_waker(&waker);
            if let std::task::Poll::Ready(value) =
                std::future::Future::poll(future.as_mut(), &mut task_cx)
            {
                answer = Some(value);
                true
            } else {
                false
            }
        });
        answer.expect("reply observed")
    }

    pub(crate) fn recv<T>(
        &mut self,
        cx: &mut TestAppContext,
        receiver: &async_channel::Receiver<T>,
    ) -> T {
        self.await_with_events(cx, receiver.recv())
            .expect("the sender is open")
    }

    pub(crate) fn step(&mut self, cx: &mut TestAppContext) {
        if let Some(pump) = &mut self.pump {
            let mut task_cx = std::task::Context::from_waker(&self.waker);
            if pump.as_mut().poll(&mut task_cx).is_ready() {
                self.pump = None;
            }
        }
        cx.run_until_parked();
        cx.run_until_parked();
    }

    pub(crate) fn wait_for_host(&self, what: &str) {
        assert!(
            self.pump.is_some(),
            "the host closed the link while the test waited for {what}"
        );
        std::thread::park();
    }

    pub(crate) fn wait_until(
        &mut self,
        cx: &mut TestAppContext,
        what: &str,
        mut ready: impl FnMut(&TestAppContext) -> bool,
    ) {
        loop {
            self.step(cx);
            if ready(cx) {
                return;
            }
            self.wait_for_host(what);
        }
    }

    pub(crate) fn settle_until(
        &mut self,
        cx: &mut VisualTestContext,
        what: &str,
        mut ready: impl FnMut(&mut VisualTestContext) -> bool,
    ) {
        loop {
            self.step(cx);
            crate::test_frames::draw_settled(cx);
            if ready(cx) {
                return;
            }
            self.wait_for_host(what);
        }
    }

    pub(crate) fn command(&mut self, cx: &mut TestAppContext, command: Command) {
        let link = self.link.clone();
        self.await_with_events(cx, link.command(command))
            .expect("typed host command");
    }

    pub(crate) fn round_trip(&mut self, cx: &mut TestAppContext) {
        let link = self.link.clone();
        self.await_with_events(cx, link.query(Query::Ping))
            .expect("the host answers a ping");
        self.step(cx);
    }

    pub(crate) fn shutdown(&mut self, cx: &mut TestAppContext, host: &SpawnedHost) {
        let link = self.link.clone();
        self.await_with_events(cx, link.shutdown())
            .expect("stop host");
        host.stopped.recv_blocking().expect("host stopped");
    }
}

pub(crate) fn attach_mux(mux: &tcode_traverse::mux::HostMux) -> LocalHostDriver {
    let connection = mux.attach(
        tcode_protocol::Principal::Full,
        tcode_client::attachment::AttachmentPolicy::LOCAL,
    );
    LocalHostDriver::from_link(HostLink::new(connection.to_host, connection.from_host))
}

pub(crate) struct ScratchDir(pub(crate) std::path::PathBuf);

impl ScratchDir {
    pub(crate) fn new(label: &str) -> Self {
        Self(scratch_root(label))
    }
}

impl std::ops::Deref for ScratchDir {
    type Target = std::path::PathBuf;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<std::path::Path> for ScratchDir {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn scratch_root(label: &str) -> std::path::PathBuf {
    static NEXT_ROOT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "tcode-{label}-{}-{}-{}",
        std::process::id(),
        tcode_services::store::now_millis(),
        NEXT_ROOT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}

pub(crate) fn project_at(id: &str, root: &std::path::Path) -> Project {
    Project {
        id: id.into(),
        name: id.into(),
        root: root.to_path_buf(),
        quick_chat: false,
        icon_path: None,
        permission_defaults: Default::default(),
        former_ids: Vec::new(),
        created_at: 0,
    }
}

pub(crate) fn thread(
    root: &std::path::Path,
    id: &str,
    project: &str,
    parent: Option<&str>,
) -> SessionMeta {
    let mut meta = SessionMeta::new(ProviderKind::Codex, root.to_path_buf(), None);
    meta.id = id.into();
    meta.project_id = Some(project.into());
    meta.parent_session_id = parent.map(str::to_string);
    meta
}

pub(crate) fn archived(cx: &TestAppContext, workspace: &Entity<WorkspaceStore>, id: &str) -> bool {
    workspace.read_with(cx, |store, _| store.is_archived_in_replica(id))
}

pub(crate) fn terminal_status(
    id: u64,
    command: Option<&str>,
    exit_code: Option<i32>,
) -> tcode_protocol::TerminalStatus {
    tcode_protocol::TerminalStatus {
        id,
        title: command.unwrap_or("zsh").into(),
        exited: exit_code.is_some(),
        command: command.map(str::to_owned),
        exit_code,
        used_by_model: command.is_some(),
    }
}

pub(crate) fn draft_status() -> SessionStatus {
    let mut status =
        tcode_protocol::test_support::session_status("draft-session", ProviderKind::Codex);
    let caps = ProviderKind::Codex.caps();
    status.title = String::new();
    status.draft = true;
    status.goal_control = caps.goals;
    status.manual_compaction = caps.manual_compaction;
    status.background_control = caps.background;
    status.steering_supported = caps.supports_steering;
    status.provider_option_descriptors = agent::permission_control(ProviderKind::Codex)
        .into_iter()
        .collect();
    status.project_id = Some("draft".into());
    status
}

pub(crate) struct LiveHost {
    pub dir: ScratchDir,
    pub host: SpawnedHost,
    pub mux: tcode_traverse::mux::HostMux,
    pub driver: LocalHostDriver,
    pub store: Entity<WorkspaceStore>,
    shutdown: bool,
}

impl LiveHost {
    pub(crate) fn new(
        cx: &mut TestAppContext,
        tag: &str,
        seed: impl FnOnce(&SessionStore, &std::path::Path),
    ) -> Self {
        Self::with_services(cx, tag, HostServices::default(), seed)
    }

    pub(crate) fn bare(
        cx: &mut TestAppContext,
        tag: &str,
        seed: impl FnOnce(&SessionStore, &std::path::Path),
    ) -> Self {
        Self::attach(
            cx,
            tag,
            HostServices::default(),
            WorkspaceAttachment::Local,
            false,
            false,
            seed,
        )
    }

    pub(crate) fn with_services(
        cx: &mut TestAppContext,
        tag: &str,
        services: HostServices,
        seed: impl FnOnce(&SessionStore, &std::path::Path),
    ) -> Self {
        Self::attach(
            cx,
            tag,
            services,
            WorkspaceAttachment::Local,
            false,
            true,
            seed,
        )
    }

    pub(crate) fn remote(
        cx: &mut TestAppContext,
        host_id: &str,
        viewer: bool,
        seed: impl FnOnce(&SessionStore, &std::path::Path),
    ) -> Self {
        Self::attach(
            cx,
            host_id,
            HostServices::default(),
            WorkspaceAttachment::Remote {
                host_id: host_id.into(),
                host_name: format!("{host_id} name"),
            },
            viewer,
            false,
            seed,
        )
    }

    pub(crate) fn attach(
        cx: &mut TestAppContext,
        tag: &str,
        services: HostServices,
        attachment: WorkspaceAttachment,
        viewer: bool,
        place_shown: bool,
        seed: impl FnOnce(&SessionStore, &std::path::Path),
    ) -> Self {
        if !cx.update(|cx| cx.has_global::<crate::attachment::ClientAttachment>()) {
            cx.update(init);
        }
        let dir = ScratchDir::new(tag);
        let disk = SessionStore::open_at(dir.0.clone()).unwrap();
        seed(&disk, &dir.0);
        let host = spawn_host(disk, services).expect("spawn test host");
        let mux =
            tcode_traverse::mux::HostMux::new(host.attachments.clone(), host.from_host.clone());
        let local = matches!(attachment, WorkspaceAttachment::Local);
        let (principal, policy) = if viewer {
            (
                tcode_protocol::Principal::Viewer {
                    device_id: "phone".into(),
                    device_name: "Phone".into(),
                },
                tcode_client::attachment::AttachmentPolicy::network(),
            )
        } else if local {
            (
                tcode_protocol::Principal::Full,
                tcode_client::attachment::AttachmentPolicy::LOCAL,
            )
        } else {
            (
                tcode_protocol::Principal::Full,
                tcode_client::attachment::AttachmentPolicy::network(),
            )
        };
        let connection = mux.attach(principal, policy);
        let mut driver = LocalHostDriver::from_link(link_to(
            &attachment,
            connection.to_host,
            connection.from_host,
        ));
        let store = cx.new(|cx| {
            WorkspaceStore::new_attached(driver.link.clone(), attachment, None, None, cx)
        });
        if place_shown {
            place_shown_threads(&store, cx);
        }
        driver.wait_until(cx, "workspace baseline", |cx| {
            store.read_with(cx, |store, _| store.baseline_ready())
        });
        Self {
            dir,
            host,
            mux,
            driver,
            store,
            shutdown: false,
        }
    }

    pub(crate) fn mux(&self) -> tcode_traverse::mux::HostMux {
        self.mux.clone()
    }

    pub(crate) fn start_draft(
        &mut self,
        cx: &mut TestAppContext,
        project_id: impl Into<String>,
        cwd: std::path::PathBuf,
    ) -> String {
        let link = self.driver.link.clone();
        let CommandResponse::SessionId(Some(id)) = self
            .driver
            .await_with_events(
                cx,
                link.command(Command::StartDraft {
                    project_id: project_id.into(),
                    cwd,
                }),
            )
            .expect("host starts a draft")
        else {
            panic!("expected session id");
        };
        id
    }

    pub(crate) fn root(&self) -> &std::path::Path {
        &self.dir.0
    }

    pub(crate) fn wait_until(
        &mut self,
        cx: &mut TestAppContext,
        what: &str,
        ready: impl FnMut(&TestAppContext) -> bool,
    ) {
        self.driver.wait_until(cx, what, ready);
    }

    pub(crate) fn command(&mut self, cx: &mut TestAppContext, command: Command) {
        self.driver.command(cx, command);
    }

    pub(crate) fn round_trip(&mut self, cx: &mut TestAppContext) {
        self.driver.round_trip(cx);
    }

    pub(crate) fn shutdown(self, cx: &mut TestAppContext) {
        self.shutdown_all(cx, Vec::new());
    }

    pub(crate) fn shutdown_all(mut self, cx: &mut TestAppContext, extra: Vec<LocalHostDriver>) {
        self.shutdown = true;
        self.driver
            .link
            .set_connection_state(ConnectionState::Connected { path: None });
        let link = self.driver.link.clone();
        self.driver
            .await_with_events(cx, link.command(Command::ShutdownAllAndFlush))
            .expect("flush the host");
        self.driver.link.close();
        for driver in &extra {
            driver.link.close();
        }
        drop(extra);
        self.host.to_host.close();
        self.host.from_host.close();
        self.host.stopped.recv_blocking().expect("host stopped");
    }
}

pub(crate) fn space_info(
    id: &str,
    project_ids: Vec<String>,
    hidden_from_threads: bool,
) -> SpaceInfo {
    SpaceInfo {
        id: id.into(),
        name: id.into(),
        created_unix: 1,
        project_ids,
        link: None,
        link_enabled: true,
        link_dead: false,
        members: vec![],
        policy: SpacePolicy::unrestricted(),
        hidden_from_threads,
    }
}

pub(crate) fn hosting_state(
    host_id: &str,
    created_space_id: Option<String>,
    spaces: Vec<SpaceInfo>,
) -> HostingState {
    HostingState {
        created_space_id,
        spaces,
        enabled: true,
        expires_in_secs: 0,
        host_id: host_id.into(),
        host_name: "Studio".into(),
        invite: None,
        devices: vec![],
        traverse: vec![],
        group: None,
        roles: None,
        own_interfaces: None,
        groups: Vec::new(),
    }
}

impl Drop for LiveHost {
    fn drop(&mut self) {
        if !self.shutdown {
            self.driver.link.close();
            self.host.to_host.close();
            self.host.from_host.close();
            let _ = self.host.stopped.recv_blocking();
        }
    }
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

pub(crate) fn open_empty_root(
    cx: &mut TestAppContext,
) -> (Entity<gpui_base::Root>, &mut VisualTestContext) {
    cx.add_window_view(|window, cx| {
        let view = cx.new(|_| crate::test_frames::EmptyRoot);
        gpui_base::Root::new(view, window, cx)
    })
}

pub(crate) fn session_activity() -> tcode_protocol::SessionActivity {
    tcode_protocol::test_support::session_activity()
}

pub(crate) fn session_status(session: &str, cwd: &std::path::Path) -> SessionStatus {
    SessionStatus {
        title: "Compact panel".into(),
        cwd: cwd.to_path_buf(),
        attachments_dir: cwd.to_path_buf(),
        provider_option_descriptors: agent::permission_control(ProviderKind::ClaudeCode)
            .into_iter()
            .collect(),
        ..tcode_protocol::test_support::session_status(session, ProviderKind::ClaudeCode)
    }
}

pub(crate) fn remote_controller(
    root: &std::path::Path,
    host_name: Option<&str>,
) -> (
    crate::remote::RemoteController,
    tcode_traverse::HostMux,
    HostLink,
    async_channel::Receiver<String>,
    async_channel::Sender<String>,
) {
    std::fs::create_dir_all(root).unwrap();
    let (to_host, host_rx) = async_channel::unbounded::<String>();
    let (host_tx, from_host) = async_channel::unbounded::<String>();
    let (attachments, _attachment_rx) = async_channel::unbounded();
    let mux = tcode_traverse::HostMux::new(attachments, from_host.clone());
    let link = HostLink::new(to_host, from_host);
    let mut controller = crate::remote::RemoteController::new(
        mux.clone(),
        root.to_path_buf(),
        None,
        link.clone(),
        Default::default(),
    );
    if let Some(name) = host_name {
        controller
            .start_hosting(
                &tcode_core::settings::TraverseSetting {
                    sources: Vec::new(),
                },
                name.into(),
            )
            .unwrap();
    }
    (controller, mux, link, host_rx, host_tx)
}

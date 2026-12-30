use std::{
    collections::{HashMap, VecDeque},
    io,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

use crate::{
    group::Roster,
    identity::DeviceIdentity,
    lan::{Arrivals, LanLookup},
    manifest::{Manifest, ManifestLoader, ManifestSource, live},
    runtime::{block_on, runtime},
    wire::{self, ClientLine, HelloRejection, HostLine, LineReader, PairRejection},
};
use async_channel::Sender;
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMap, RelayUrl, TransportAddr,
    endpoint::{ConnectError, Connection, ConnectionError, SendStream, presets},
};
use tcode_client::{
    ConnectionFailure, ConnectionState,
    host::{LiveHost, StreamTarget, Transport, Tunnel, TunnelFuture, TunnelOpener},
    outgoing::{Outgoing, OutgoingReceiver, subscription_key},
    pairing::{PairInvite, PairedHost},
    recovery::{Backoff, Wake},
};
use tcode_protocol::PathInfo;

const CLOSE_UNPAIRED: u32 = 1;
const CLOSE_REVOKED: u32 = 3;

pub(crate) struct ClientEndpoint {
    endpoint: Endpoint,
    lookups: Arc<Lookups>,
}

#[derive(Default)]
pub(crate) struct DeviceEndpoint {
    open: Mutex<Option<Arc<ClientEndpoint>>>,
    binding: tokio::sync::Mutex<()>,
    transports: Mutex<Vec<Outgoing>>,
    relays: tokio::sync::watch::Sender<Vec<String>>,
}

struct Lookups {
    endpoint: Endpoint,
    data_dir: PathBuf,
    lan: LanLookup,
    arrivals: Arrivals,
    sources: Mutex<HashMap<ManifestSource, Source>>,
    relays: tokio::sync::Mutex<RelayMap>,
    relay_urls: tokio::sync::watch::Sender<Vec<String>>,
}

fn relay_urls(relays: &RelayMap) -> Vec<String> {
    let mut urls: Vec<String> = relays
        .urls::<Vec<_>>()
        .iter()
        .map(ToString::to_string)
        .collect();
    urls.sort();
    urls
}

struct Source {
    loader: ManifestLoader,
    manifest: Option<Arc<Manifest>>,
    pinned: usize,
    refresher: Option<tokio::task::AbortHandle>,
}

impl Drop for Source {
    fn drop(&mut self) {
        if let Some(refresher) = &self.refresher {
            refresher.abort();
        }
    }
}

fn saved_addrs(data_dir: &Path, id: EndpointId) -> Vec<std::net::SocketAddr> {
    let id = id.to_string();
    crate::hosts::load_hosts(data_dir)
        .unwrap_or_default()
        .iter()
        .filter(|host| host.host_id == id)
        .flat_map(|host| host.addrs.iter().filter_map(|addr| addr.parse().ok()))
        .collect()
}

async fn watch_addresses(
    mut addresses: impl iroh::Watcher<Value = EndpointAddr>,
    inner: Weak<crate::identity::DeviceInner>,
) {
    let mut known = addresses.get().ip_addrs().copied().collect();
    while crate::lan::address_change(&mut addresses, &mut known)
        .await
        .is_some()
    {
        let Some(inner) = inner.upgrade() else {
            return;
        };
        log::info!("local network addresses changed");
        DeviceIdentity::from_inner(inner).probe_transports();
    }
}

fn saved_sources(data_dir: &Path) -> Vec<ManifestSource> {
    let hosts = crate::hosts::load_hosts(data_dir).unwrap_or_else(|error| {
        log::error!("could not read hosts.json: {error}");
        Vec::new()
    });
    let mut sources = Vec::new();
    for source in hosts
        .iter()
        .flat_map(|host| ManifestSource::from_traverse(&host.traverse))
    {
        if !sources.contains(&source) {
            sources.push(source);
        }
    }
    sources
}

impl Lookups {
    fn unmetered(&self, relay: &str) -> bool {
        self.manifests()
            .iter()
            .any(|manifest| manifest.unmetered(relay))
    }

    fn manifests(&self) -> Vec<Arc<Manifest>> {
        self.sources
            .lock()
            .unwrap()
            .values()
            .filter_map(|source| source.manifest.clone())
            .collect()
    }

    async fn apply(&self) {
        let relays = self.relays.lock().await;
        let manifests = self.manifests();
        let wanted = RelayMap::empty();
        for manifest in &manifests {
            wanted.extend(&manifest.relay_map());
        }
        live::install_lookups(
            &self.endpoint,
            manifests.iter().map(Arc::as_ref),
            None,
            Some((&self.lan, &self.arrivals)),
        );
        live::sync_relays(&self.endpoint, &relays, &wanted).await;
        self.relay_urls.send_replace(relay_urls(&wanted));
    }

    async fn ensure(self: &Arc<Self>, source: &ManifestSource, pin: bool) {
        let claimed = self.claim(&mut self.sources.lock().unwrap(), source, pin);
        if let Some(loader) = claimed {
            self.load(source, loader).await;
        }
    }

    fn claim(
        &self,
        sources: &mut HashMap<ManifestSource, Source>,
        source: &ManifestSource,
        pin: bool,
    ) -> Option<ManifestLoader> {
        if self.endpoint.is_closed() {
            return None;
        }
        if let Some(known) = sources.get_mut(source) {
            known.pinned += usize::from(pin);
            return None;
        }
        let loader = ManifestLoader::new(source.clone(), &self.data_dir);
        sources.insert(
            source.clone(),
            Source {
                loader: loader.clone(),
                manifest: None,
                pinned: usize::from(pin),
                refresher: None,
            },
        );
        Some(loader)
    }

    async fn load(self: &Arc<Self>, source: &ManifestSource, loader: ManifestLoader) {
        match loader.startup().await {
            Ok(manifest) => self.adopt(source, Some(manifest)).await,
            Err(error) => {
                log::warn!("Traverse manifest unavailable: {error}; retrying in the background");
                self.adopt(source, None).await;
            }
        }
    }

    async fn ensure_all(self: &Arc<Self>, sources: &[ManifestSource], pin: bool) {
        let mut fetches = tokio::task::JoinSet::new();
        for source in sources {
            let lookups = self.clone();
            let source = source.clone();
            fetches.spawn(async move { lookups.ensure(&source, pin).await });
        }
        fetches.join_all().await;
    }

    fn unpin(&self, source: &ManifestSource) {
        if let Some(known) = self.sources.lock().unwrap().get_mut(source) {
            known.pinned = known.pinned.saturating_sub(1);
        }
    }

    async fn adopt(self: &Arc<Self>, source: &ManifestSource, manifest: Option<Arc<Manifest>>) {
        {
            let mut sources = self.sources.lock().unwrap();
            let Some(known) = sources.get_mut(source) else {
                return;
            };
            let in_hand = manifest.is_some();
            known.manifest = manifest;
            let lookups = self.clone();
            let refreshed = source.clone();
            known.refresher = Some(known.loader.spawn_refresh(move |manifest| {
                let lookups = lookups.clone();
                let source = refreshed.clone();
                async move {
                    let Some(manifest) = manifest else {
                        return;
                    };
                    log::info!("applying the refreshed Traverse manifest for {source:?}");
                    let installed = match lookups.sources.lock().unwrap().get_mut(&source) {
                        Some(known) => {
                            known.manifest = Some(manifest);
                            true
                        }
                        None => false,
                    };
                    if installed {
                        lookups.apply().await;
                    }
                }
            }));
            if !in_hand {
                return;
            }
        }
        self.apply().await;
    }

    async fn reconcile(self: &Arc<Self>) {
        let (dropped, claimed) = {
            let mut sources = self.sources.lock().unwrap();
            let wanted = saved_sources(&self.data_dir);
            let before = sources.len();
            sources.retain(|source, known| known.pinned > 0 || wanted.contains(source));
            let dropped = sources.len() != before;
            let claimed: Vec<_> = wanted
                .into_iter()
                .filter_map(|source| {
                    let loader = self.claim(&mut sources, &source, false)?;
                    Some((source, loader))
                })
                .collect();
            (dropped, claimed)
        };
        if dropped {
            self.apply().await;
        }
        let mut fetches = tokio::task::JoinSet::new();
        for (source, loader) in claimed {
            let lookups = self.clone();
            fetches.spawn(async move { lookups.load(&source, loader).await });
        }
        fetches.join_all().await;
    }
}

impl DeviceIdentity {
    pub(crate) async fn client(&self) -> io::Result<Arc<ClientEndpoint>> {
        if let Some(client) = self.open_client() {
            return Ok(client);
        }
        let device = self.clone();
        runtime()
            .spawn(async move { device.bind_client().await })
            .await
            .map_err(io::Error::other)?
    }

    fn open_client(&self) -> Option<Arc<ClientEndpoint>> {
        self.inner().endpoint.open.lock().unwrap().clone()
    }

    async fn bind_client(&self) -> io::Result<Arc<ClientEndpoint>> {
        let inner = self.inner();
        let _binding = inner.endpoint.binding.lock().await;
        if let Some(client) = self.open_client() {
            return Ok(client);
        }
        let secret_key = inner.secret_key.clone();
        let mut in_hand = Vec::new();
        let mut to_fetch = Vec::new();
        let relays = RelayMap::empty();
        for source in saved_sources(&inner.data_dir) {
            let loader = ManifestLoader::new(source.clone(), &inner.data_dir);
            match loader.current() {
                Ok(manifest) => {
                    relays.extend(&manifest.relay_map());
                    in_hand.push((source, loader, manifest));
                }
                Err(_) => to_fetch.push(source),
            }
        }
        let saved_dir = inner.data_dir.clone();
        let lan = LanLookup::new(
            move |id| saved_addrs(&saved_dir, id),
            inner.lan.lock().unwrap().clone(),
        );
        let arrivals = Arrivals::new();
        let endpoint = Endpoint::builder(presets::Minimal)
            .relay_mode(iroh::RelayMode::Custom(relays.clone()))
            .secret_key(secret_key)
            .transport_config(wire::transport_config())
            .address_lookup(arrivals.announcing(lan.clone()))
            .bind()
            .await
            .map_err(io::Error::other)?;
        let lookups = Arc::new(Lookups {
            endpoint: endpoint.clone(),
            data_dir: inner.data_dir.clone(),
            lan,
            arrivals,
            sources: Mutex::new(HashMap::new()),
            relays: tokio::sync::Mutex::new(relays.clone()),
            relay_urls: inner.endpoint.relays.clone(),
        });
        inner.endpoint.relays.send_replace(relay_urls(&relays));
        runtime().spawn(
            endpoint
                .closed()
                .run_until(watch_addresses(endpoint.watch_addr(), self.downgrade())),
        );
        for (source, loader, manifest) in in_hand {
            lookups.sources.lock().unwrap().insert(
                source.clone(),
                Source {
                    loader,
                    manifest: None,
                    pinned: 0,
                    refresher: None,
                },
            );
            lookups.adopt(&source, Some(manifest)).await;
        }
        for source in to_fetch {
            let claimed = lookups.claim(&mut lookups.sources.lock().unwrap(), &source, false);
            let Some(loader) = claimed else {
                continue;
            };
            let lookups = lookups.clone();
            runtime().spawn(async move { lookups.load(&source, loader).await });
        }
        let client = Arc::new(ClientEndpoint { endpoint, lookups });
        *inner.endpoint.open.lock().unwrap() = Some(client.clone());
        Ok(client)
    }

    async fn close_client(&self) {
        let slot = &self.inner().endpoint;
        let _binding = slot.binding.lock().await;
        let Some(client) = slot.open.lock().unwrap().take() else {
            return;
        };
        client.endpoint.close().await;
        client.lookups.sources.lock().unwrap().clear();
        slot.relays.send_replace(Vec::new());
    }

    pub fn network_changed(&self) {
        let Some(client) = self.open_client() else {
            return;
        };
        runtime().spawn(async move { client.endpoint.network_change().await });
        self.probe_transports();
    }

    fn probe_transports(&self) {
        let mut transports = self.inner().endpoint.transports.lock().unwrap();
        transports.retain(|transport| !transport.is_closed());
        for transport in transports.iter() {
            transport.wake(Wake::Probe);
        }
    }

    pub fn hosts_changed(&self) {
        let Some(client) = self.open_client() else {
            return;
        };
        let lookups = client.lookups.clone();
        runtime().spawn(async move { lookups.reconcile().await });
    }

    pub fn relay_changes(&self) -> tokio::sync::watch::Receiver<Vec<String>> {
        self.inner().endpoint.relays.subscribe()
    }
}

impl ClientEndpoint {
    async fn ensure_lookups(&self, traverse: &[String]) {
        self.lookups
            .ensure_all(&ManifestSource::from_traverse(traverse), false)
            .await;
    }

    async fn dial(
        &self,
        addr: EndpointAddr,
        alpn: &'static [u8],
        network_changed: &tokio::sync::Notify,
    ) -> Result<Connection, ConnectError> {
        use tokio::sync::broadcast::error::RecvError;
        let mut arrivals = self.lookups.arrivals.subscribe();
        let mut known = addr.addrs.clone();
        let mut attempts = tokio::task::JoinSet::new();
        let dial = |attempts: &mut tokio::task::JoinSet<_>| {
            let (endpoint, addr) = (self.endpoint.clone(), addr.clone());
            attempts.spawn(async move { endpoint.connect(addr, alpn).await });
        };
        dial(&mut attempts);
        loop {
            tokio::select! {
                Some(attempt) = attempts.join_next() => match attempt {
                    Ok(Err(_)) if !attempts.is_empty() => {}
                    Ok(result) => return result,
                    Err(error) => std::panic::resume_unwind(error.into_panic()),
                },
                arrival = arrivals.recv() => {
                    let new = match arrival {
                        Ok(found) if found.id == addr.id => {
                            let before = known.len();
                            known.extend(found.addrs);
                            known.len() > before
                        }
                        Ok(_) | Err(RecvError::Closed) => false,
                        Err(RecvError::Lagged(_)) => true,
                    };
                    if new {
                        dial(&mut attempts);
                    }
                }
                () = network_changed.notified() => dial(&mut attempts),
            }
        }
    }
}

pub use tcode_client::pairing::PairError;

pub(crate) fn dial_addr(
    host_id: &str,
    relay: Option<&str>,
    addrs: &[String],
) -> Option<EndpointAddr> {
    let id: EndpointId = host_id.parse().ok()?;
    let mut transport_addrs = Vec::new();
    if let Some(relay) = relay.and_then(|relay| relay.parse::<RelayUrl>().ok()) {
        transport_addrs.push(TransportAddr::Relay(relay));
    }
    for addr in addrs {
        if let Ok(addr) = addr.parse::<std::net::SocketAddr>() {
            transport_addrs.push(TransportAddr::Ip(addr));
        }
    }
    Some(EndpointAddr::from_parts(id, transport_addrs))
}

pub async fn pair(
    invite: &PairInvite,
    address: Option<IpAddr>,
    device: &DeviceIdentity,
) -> Result<PairedHost, PairError> {
    let client = device
        .client()
        .await
        .map_err(|error| PairError::Unreachable(error.to_string()))?;
    let typed: Vec<String> = address
        .map(|ip| SocketAddr::new(ip, invite.port).to_string())
        .into_iter()
        .collect();
    let addr = dial_addr(&invite.host_id, invite.relay.as_deref(), &typed)
        .ok_or_else(|| PairError::Protocol("invalid machine id".into()))?;
    let sources = ManifestSource::from_traverse(&invite.traverse);
    client.lookups.ensure_all(&sources, true).await;
    let result = pair_exchange(&client, addr, invite, device).await;
    for source in &sources {
        client.lookups.unpin(source);
    }
    if result.is_err() && !sources.is_empty() {
        client.lookups.reconcile().await;
    }
    result.map(|mut host| {
        crate::identity::push_addrs(&mut host.addrs, typed);
        host
    })
}

async fn pair_exchange(
    client: &ClientEndpoint,
    addr: EndpointAddr,
    invite: &PairInvite,
    device: &DeviceIdentity,
) -> Result<PairedHost, PairError> {
    let connection = client
        .dial(addr, wire::ALPN_PAIR, &tokio::sync::Notify::new())
        .await
        .map_err(|error| PairError::Unreachable(format!("{error:#}")))?;
    client.lookups.lan.connected(connection.remote_id());
    let exchange = async {
        let (mut send, recv) = connection
            .open_bi()
            .await
            .map_err(|error| PairError::Lost(error.to_string()))?;
        wire::finish_line(
            &mut send,
            &ClientLine::Pair {
                secret: invite.secret.clone(),
                space: invite.space.clone(),
                device: device.claim(),
            },
        )
        .await
        .map_err(|error| PairError::Lost(error.to_string()))?;
        let mut reader = wire::reader(recv);
        match wire::read_control_within::<HostLine>(&mut reader, crate::group::MAX_ROSTER_LINE)
            .await
            .map_err(|error| PairError::Protocol(error.to_string()))?
        {
            HostLine::Paired {
                host_name,
                space_name,
                group,
                groups,
            } => {
                let mut host = invite.paired(host_name);
                host.space_name = space_name;
                host.paired = groups.is_empty();
                let rosters = rosters(group, groups);
                host.groups = rosters
                    .iter()
                    .map(|roster| {
                        let row = roster
                            .machines
                            .iter()
                            .find(|machine| machine.id == host.host_id);
                        crate::hosts::host_group(roster, row)
                    })
                    .collect();
                learn_addresses(&mut host, &connection);
                if !rosters.is_empty() {
                    persist_rosters(device, |hosts, local| {
                        for roster in &rosters {
                            crate::hosts::apply_roster(hosts, roster, local);
                        }
                    });
                }
                Ok(host)
            }
            HostLine::PairRejected { reason } => Err(match reason {
                PairRejection::Invalid => PairError::Invalid,
                PairRejection::Disabled => PairError::Disabled,
                PairRejection::Busy => PairError::Busy,
                PairRejection::AlreadyMember => PairError::AlreadyMember,
                PairRejection::SpaceUnavailable => PairError::SpaceUnavailable,
                PairRejection::Other => PairError::Protocol(
                    "the machine refused for a reason this version does not know".into(),
                ),
            }),
            HostLine::Refused { reason } => Err(PairError::Protocol(reason)),
            other => Err(PairError::Protocol(format!("unexpected reply {other:?}"))),
        }
    };
    let result = exchange.await;
    connection.close(0_u32.into(), b"done");
    result
}

pub fn pair_blocking(
    invite: &PairInvite,
    address: Option<IpAddr>,
    device: &DeviceIdentity,
) -> Result<PairedHost, PairError> {
    block_on(pair(invite, address, device))
}

#[derive(Clone, Default)]
pub struct AttachmentTunnels {
    current: Arc<Mutex<Option<Connection>>>,
}

impl AttachmentTunnels {
    fn set(&self, connection: Option<Connection>) {
        *self.current.lock().unwrap() = connection;
    }
}

impl TunnelOpener for AttachmentTunnels {
    fn open(&self, target: StreamTarget) -> TunnelFuture {
        let current = self.current.lock().unwrap().clone();
        Box::pin(async move {
            let connection = current.ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotConnected, "not connected to the machine")
            })?;
            let (done, result) = async_channel::bounded::<io::Result<Tunnel>>(1);
            runtime().spawn(async move {
                let _ = done
                    .send(crate::tunnel::open(&connection, target).await)
                    .await;
            });
            result
                .recv()
                .await
                .unwrap_or_else(|_| Err(io::Error::other("tunnel opener stopped")))
        })
    }
}

impl tcode_client::original::OriginalOpener for AttachmentTunnels {
    fn open(
        &self,
        target: tcode_protocol::OriginalTarget,
    ) -> tcode_client::original::OriginalFuture<'static, tcode_client::original::OpenedOriginal>
    {
        let connection = self.current.lock().unwrap().clone();
        Box::pin(async move {
            let connection = connection
                .ok_or_else(|| tcode_client::original::error("not connected to the machine"))?;
            let (done, result) = async_channel::bounded(1);
            struct Cancel(
                async_channel::Receiver<
                    Result<tcode_client::original::OpenedOriginal, tcode_protocol::ProtocolError>,
                >,
            );
            impl Drop for Cancel {
                fn drop(&mut self) {
                    self.0.close();
                }
            }
            let cancel = Cancel(result);
            runtime().spawn(async move {
                tokio::select! {
                    opened = crate::original::open(&connection, target) => { let _ = done.try_send(opened); }
                    _ = done.closed() => {}
                }
            });
            cancel
                .0
                .recv()
                .await
                .map_err(tcode_client::original::error)?
        })
    }
}

pub fn connect(host: &PairedHost, device: &DeviceIdentity) -> Transport {
    let (to_host, outgoing) = tcode_client::outgoing::channel();
    let (incoming, from_host) = async_channel::unbounded();
    let (state_tx, state) = async_channel::unbounded();
    let tunnels = AttachmentTunnels::default();
    let originals = Arc::new(tunnels.clone());
    let current_host = LiveHost::with_tunnels(host.clone(), Arc::new(tunnels.clone()));
    let live = current_host.clone();
    device
        .inner()
        .endpoint
        .transports
        .lock()
        .unwrap()
        .push(to_host.clone());
    let device = device.clone();
    runtime().spawn(async move {
        connection_loop(
            device,
            live,
            tunnels,
            Arc::new(outgoing),
            incoming,
            StateSender::new(state_tx),
        )
        .await;
    });
    Transport {
        originals: Some(originals),
        to_host,
        from_host,
        state,
        current_host: Some(current_host),
    }
}

struct Established {
    connection: Connection,
    send: SendStream,
    reader: LineReader,
    version: tcode_protocol::BuildVersion,
}

struct StateSender {
    tx: Sender<ConnectionState>,
    link: Mutex<Link>,
}

#[derive(Clone)]
struct Link {
    phase: Phase,
    path: Option<PathInfo>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Down,
    Syncing,
    Connected,
}

impl StateSender {
    fn new(tx: Sender<ConnectionState>) -> Self {
        Self {
            tx,
            link: Mutex::new(Link {
                phase: Phase::Down,
                path: None,
            }),
        }
    }

    async fn send(
        &self,
        state: ConnectionState,
    ) -> Result<(), async_channel::SendError<ConnectionState>> {
        debug_assert!(
            !matches!(
                state,
                ConnectionState::Connected { .. } | ConnectionState::Syncing { .. }
            ),
            "syncing() and connected() carry the path"
        );
        *self.link.lock().unwrap() = Link {
            phase: Phase::Down,
            path: None,
        };
        self.tx.send(state).await
    }

    async fn syncing(&self, path: PathInfo) {
        *self.link.lock().unwrap() = Link {
            phase: Phase::Syncing,
            path: Some(path),
        };
        self.publish().await;
    }

    async fn connected(&self) {
        self.link.lock().unwrap().phase = Phase::Connected;
        self.publish().await;
    }

    async fn set_path(&self, path: PathInfo) {
        {
            let mut link = self.link.lock().unwrap();
            if link.phase == Phase::Down || link.path.as_ref() == Some(&path) {
                return;
            }
            link.path = Some(path);
        }
        self.publish().await;
    }

    async fn publish(&self) {
        let link = self.link.lock().unwrap().clone();
        let state = match link.phase {
            Phase::Down => return,
            Phase::Syncing => ConnectionState::Syncing { path: link.path },
            Phase::Connected => ConnectionState::Connected { path: link.path },
        };
        let _ = self.tx.send(state).await;
    }
}

async fn path_info(device: &DeviceIdentity, connection: &Connection) -> PathInfo {
    let mut path = crate::host::path_info(connection);
    if let Some(relay) = &path.relay
        && let Ok(client) = device.client().await
    {
        path.unmetered = client.lookups.unmetered(relay);
    }
    path
}

async fn watch_paths(
    device: DeviceIdentity,
    connection: Connection,
    live: LiveHost,
    state: Arc<StateSender>,
) {
    use futures_lite::StreamExt as _;
    let mut events = connection.path_events();
    state.set_path(path_info(&device, &connection).await).await;
    while events.next().await.is_some() {
        state.set_path(path_info(&device, &connection).await).await;
        let mut host = live.snapshot();
        if learn_addresses(&mut host, &connection) {
            live.authenticated(&host);
            persist_addresses(&device, &host);
        }
    }
}

async fn connection_loop(
    device: DeviceIdentity,
    live: LiveHost,
    tunnels: AttachmentTunnels,
    outgoing: Arc<OutgoingReceiver>,
    incoming: Sender<String>,
    state: StateSender,
) {
    let state = Arc::new(state);
    let mut host = live.snapshot();
    let mut buffered = VecDeque::<String>::new();
    let mut backoff = Backoff::default();
    let mut reason = None;
    while !outgoing.is_closed() && !incoming.is_closed() {
        outgoing.discard_retained_writes(&mut buffered);
        let _ = state
            .send(ConnectionState::Reconnecting {
                attempt: backoff.attempt(),
                reason: reason.clone(),
            })
            .await;
        let mut stable_ms = 0;
        let mut park = false;
        let established = {
            let network_changed = tokio::sync::Notify::new();
            let establishing = std::pin::pin!(establish(&device, &host, &network_changed));
            let mut establishing = Some(establishing);
            loop {
                let Some(attempt) = establishing.as_mut() else {
                    break None;
                };
                tokio::select! {
                    result = attempt => break Some(result),
                    wake = outgoing.wake.recv() => match wake {
                        Ok(Wake::Probe) => network_changed.notify_one(),
                        Ok(Wake::Reconnect) => break None,
                        Ok(Wake::Park) => {
                            park = true;
                            break None;
                        }
                        Err(_) => { establishing = None; }
                    },
                }
            }
        };
        let Some(established) = established else {
            if outgoing.is_closed() {
                break;
            }
            if park {
                parked(&device, &outgoing, &mut buffered).await;
            }
            continue;
        };
        let failure = match established {
            Ok(established) => {
                learn_addresses(&mut host, &established.connection);
                host.version = Some(established.version.clone());
                live.authenticated(&host);
                persist_addresses(&device, &host);
                tunnels.set(Some(established.connection.clone()));
                state
                    .syncing(path_info(&device, &established.connection).await)
                    .await;
                let paths = tokio::spawn(watch_paths(
                    device.clone(),
                    established.connection.clone(),
                    live.clone(),
                    state.clone(),
                ));
                let started = Instant::now();
                let lost =
                    relay_connected(established, &outgoing, &incoming, &state, &mut buffered).await;
                paths.abort();
                tunnels.set(None);
                if lost.healthy {
                    stable_ms = started.elapsed().as_millis() as u64;
                }
                match lost.wake {
                    Some(Wake::Reconnect) => continue,
                    Some(Wake::Park) => {
                        let _ = state
                            .send(ConnectionState::Reconnecting {
                                attempt: backoff.attempt(),
                                reason: None,
                            })
                            .await;
                        parked(&device, &outgoing, &mut buffered).await;
                        continue;
                    }
                    _ => {}
                }
                lost.failure
            }
            Err(failure) => failure,
        };
        if failure.is_terminal() {
            let _ = state
                .send(ConnectionState::Offline { reason: failure })
                .await;
            incoming.close();
            return;
        }
        if outgoing.is_closed() || incoming.is_closed() {
            break;
        }
        reason = Some(failure);
        let delay = backoff.failed(stable_ms, jitter_sample());
        let _ = state
            .send(ConnectionState::Reconnecting {
                attempt: backoff.attempt(),
                reason: reason.clone(),
            })
            .await;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(delay);
        if park_or_backoff(&outgoing, &mut buffered, Some(deadline)).await == Some(Wake::Park) {
            parked(&device, &outgoing, &mut buffered).await;
        }
    }
    let _ = state
        .send(ConnectionState::Offline {
            reason: ConnectionFailure::HostClosed,
        })
        .await;
    incoming.close();
}

async fn establish(
    device: &DeviceIdentity,
    host: &PairedHost,
    network_changed: &tokio::sync::Notify,
) -> Result<Established, ConnectionFailure> {
    let client = device.client().await.map_err(|error| {
        log::error!("device endpoint unavailable: {error}");
        ConnectionFailure::Unreachable(Some(format!("device endpoint unavailable: {error}")))
    })?;
    let addr = dial_addr(&host.host_id, host.relay.as_deref(), &host.addrs).ok_or_else(|| {
        log::warn!(
            "{:?} is not a machine id; the saved machine cannot be dialled",
            host.host_id
        );
        ConnectionFailure::Unreachable(Some("invalid machine id".into()))
    })?;
    client.ensure_lookups(&host.traverse).await;
    let connection = match client.dial(addr, wire::ALPN_MAIN, network_changed).await {
        Ok(connection) => connection,
        Err(error) => {
            log::debug!("connection to {} failed: {error:#}", host.host_id);
            return Err(ConnectionFailure::Unreachable(Some(format!("{error:#}"))));
        }
    };
    client.lookups.lan.connected(connection.remote_id());
    let handshake = async {
        let (mut send, recv) = connection
            .open_bi()
            .await
            .map_err(|error| ConnectionFailure::Unreachable(Some(error.to_string())))?;
        wire::write_line(
            &mut send,
            &ClientLine::Hello {
                protocol_version: tcode_protocol::PROTOCOL_VERSION,
                device: device.claim(),
                version: Some(device.version()),
            },
        )
        .await
        .map_err(|error| ConnectionFailure::Unreachable(Some(error.to_string())))?;
        let mut reader = wire::reader(recv);
        let reply =
            match wire::read_control_within::<HostLine>(&mut reader, crate::group::MAX_ROSTER_LINE)
                .await
            {
                Ok(reply) => reply,
                Err(error) => {
                    return Err(connection
                        .close_reason()
                        .map(|reason| close_failure(&reason))
                        .unwrap_or_else(|| {
                            if error.kind() == io::ErrorKind::TimedOut {
                                ConnectionFailure::Timeout
                            } else {
                                ConnectionFailure::Unreachable(Some(error.to_string()))
                            }
                        }));
                }
            };
        match reply {
            HostLine::HelloOk {
                protocol_version,
                group,
                groups,
                version,
                ..
            } => {
                let theirs = wire::peer_version(protocol_version, version);
                persist_version(device, &host.host_id, &theirs);
                if !device.version().connects_with(&theirs) {
                    return Err(ConnectionFailure::ProtocolMismatch(Some(Box::new(theirs))));
                }
                let rosters = rosters(group, groups);
                persist_rosters(device, |hosts, local| {
                    crate::hosts::apply_hello(hosts, &host.host_id, &rosters, local);
                });
                Ok((send, reader, theirs))
            }
            HostLine::HelloRejected {
                reason: HelloRejection::Protocol,
                version,
            } => {
                if let Some(theirs) = &version {
                    persist_version(device, &host.host_id, theirs);
                }
                Err(ConnectionFailure::ProtocolMismatch(version.map(Box::new)))
            }
            HostLine::HelloRejected {
                reason: HelloRejection::Unpaired,
                ..
            } => Err(ConnectionFailure::AuthenticationRejected),
            HostLine::HelloRejected {
                reason: HelloRejection::Closed,
                ..
            } => Err(ConnectionFailure::AccessClosed),
            other => Err(ConnectionFailure::Unreachable(Some(format!(
                "unexpected reply {other:?}"
            )))),
        }
    };
    match handshake.await {
        Ok((send, reader, version)) => Ok(Established {
            connection,
            send,
            reader,
            version,
        }),
        Err(failure) => {
            connection.close(0_u32.into(), b"hello failed");
            Err(failure)
        }
    }
}

fn close_failure(reason: &ConnectionError) -> ConnectionFailure {
    match reason {
        ConnectionError::ApplicationClosed(close)
            if close.error_code == CLOSE_UNPAIRED.into()
                || close.error_code == CLOSE_REVOKED.into() =>
        {
            ConnectionFailure::AuthenticationRejected
        }
        ConnectionError::ApplicationClosed(_) | ConnectionError::ConnectionClosed(_) => {
            ConnectionFailure::HostClosed
        }
        ConnectionError::TimedOut => ConnectionFailure::Timeout,
        other => ConnectionFailure::Unreachable(Some(other.to_string())),
    }
}

fn learn_addresses(host: &mut PairedHost, connection: &Connection) -> bool {
    let before = (host.addrs.clone(), host.relay.clone());
    let paths = connection.paths();
    let mut addrs = Vec::new();
    for path in paths.iter() {
        match path.remote_addr() {
            TransportAddr::Ip(addr) => addrs.push(addr.to_string()),
            TransportAddr::Relay(url) => host.relay = Some(url.to_string()),
            _ => {}
        }
    }
    crate::identity::push_addrs(&mut host.addrs, addrs);
    (host.addrs.clone(), host.relay.clone()) != before
}

fn rosters(group: Option<Roster>, groups: Vec<Roster>) -> Vec<Roster> {
    if groups.is_empty() {
        group.into_iter().collect()
    } else {
        groups
    }
}

fn persist_rosters(
    device: &DeviceIdentity,
    apply: impl FnOnce(&mut Vec<PairedHost>, Option<&str>),
) {
    let local = match crate::identity::existing_machine_id(device.data_dir()) {
        Ok(id) => id.map(|id| id.to_string()),
        Err(error) => {
            log::error!(
                "could not save the group's machines: {}: {error}",
                crate::identity::HOST_FILE
            );
            return;
        }
    };
    let mut changed = false;
    let result = crate::hosts::update_hosts(device.data_dir(), |hosts| {
        let before = hosts.clone();
        apply(hosts, local.as_deref());
        changed = *hosts != before;
    });
    match result {
        Ok(()) if changed => device.hosts_changed(),
        Ok(()) => {}
        Err(error) => log::error!("could not save the group's machines: {error}"),
    }
}

fn persist_version(device: &DeviceIdentity, host_id: &str, version: &tcode_protocol::BuildVersion) {
    let mut changed = false;
    let result = crate::hosts::update_hosts(device.data_dir(), |hosts| {
        if let Some(saved) = hosts.iter_mut().find(|saved| saved.host_id == host_id)
            && saved.version.as_ref() != Some(version)
        {
            saved.version = Some(version.clone());
            changed = true;
        }
    });
    match result {
        Ok(()) if changed => device.hosts_changed(),
        Ok(()) => {}
        Err(error) => log::error!("could not save the machine's version: {error}"),
    }
}

pub async fn request_update(
    host: &PairedHost,
    device: &DeviceIdentity,
    request: tcode_protocol::UpdateRequest,
) -> Result<tcode_protocol::UpdateReply, ConnectionFailure> {
    let unreachable =
        |error: &dyn std::fmt::Display| ConnectionFailure::Unreachable(Some(error.to_string()));
    let client = device
        .client()
        .await
        .map_err(|error| unreachable(&format!("device endpoint unavailable: {error}")))?;
    let addr = dial_addr(&host.host_id, host.relay.as_deref(), &host.addrs)
        .ok_or_else(|| unreachable(&"invalid machine id"))?;
    client.ensure_lookups(&host.traverse).await;
    let connection = client
        .dial(addr, wire::ALPN_MAIN, &tokio::sync::Notify::new())
        .await
        .map_err(|error| unreachable(&format!("{error:#}")))?;
    let exchange = async {
        let (mut send, recv) = connection
            .open_bi()
            .await
            .map_err(|error| unreachable(&error))?;
        wire::finish_line(&mut send, &ClientLine::Update { request })
            .await
            .map_err(|error| unreachable(&error))?;
        let mut reader = wire::reader(recv);
        let line = tokio::time::timeout(
            wire::CONTROL_TIMEOUT,
            wire::read_line(&mut reader, wire::MAX_CONTROL_LINE),
        )
        .await
        .map_err(|_| ConnectionFailure::Timeout)?;
        Ok(wire::update_answer(line))
    };
    let reply: Result<tcode_protocol::UpdateReply, ConnectionFailure> = exchange.await;
    if let Ok(tcode_protocol::UpdateReply {
        version: Some(version),
        ..
    }) = &reply
    {
        persist_version(device, &host.host_id, version);
    }
    connection.close(0_u32.into(), b"done");
    reply
}

fn persist_addresses(device: &DeviceIdentity, host: &PairedHost) {
    let result = crate::hosts::update_hosts(device.data_dir(), |hosts| {
        if let Some(saved) = hosts.iter_mut().find(|saved| saved.host_id == host.host_id) {
            saved.relay = host.relay.clone();
            saved.addrs = host.addrs.clone();
        }
    });
    if let Err(error) = result {
        log::error!("could not persist the machine's addresses: {error}");
    }
}

struct Lost {
    failure: ConnectionFailure,
    healthy: bool,
    wake: Option<Wake>,
}

async fn relay_connected(
    established: Established,
    outgoing: &Arc<OutgoingReceiver>,
    incoming: &Sender<String>,
    state: &StateSender,
    buffered: &mut VecDeque<String>,
) -> Lost {
    let Established {
        connection,
        send,
        reader,
        ..
    } = established;
    let mut send = wire::LineWriter::new(send);
    let mut reader = wire::LineStream::new(reader);
    let (lines_tx, lines_rx) = async_channel::unbounded::<String>();
    let reader_task = tokio::spawn(async move {
        loop {
            match reader.read_line(wire::MAX_LINE).await {
                Ok(Some(line)) => {
                    if lines_tx.send(line).await.is_err() {
                        return Ok(());
                    }
                }
                Ok(None) => return Ok(()),
                Err(error) => return Err(error),
            }
        }
    });
    let (wire_tx, wire_rx) = async_channel::unbounded::<String>();
    let writer_outgoing = outgoing.clone();
    let writer_task = tokio::spawn(async move {
        let mut unsent = Vec::new();
        while let Ok(line) = wire_rx.recv().await {
            if send.write_line(&line).await.is_err() {
                unsent.push(line);
                break;
            }
            if subscription_key(&line).is_none() {
                writer_outgoing.sent(&line);
            }
        }
        while let Ok(line) = wire_rx.try_recv() {
            unsent.push(line);
        }
        unsent
    });
    while let Some(line) = buffered.pop_front() {
        if subscription_key(&line).is_none() {
            let _ = wire_tx.send(line).await;
        }
    }
    let mut healthy = false;
    let mut connected = false;
    let lost = loop {
        tokio::select! {
            line = outgoing.recv() => match line {
                Ok(line) => {
                    if wire_tx.send(line).await.is_err() {
                        break Lost { failure: ConnectionFailure::Unreachable(None), healthy, wake: None };
                    }
                }
                Err(_) => break Lost { failure: ConnectionFailure::HostClosed, healthy, wake: None },
            },
            line = lines_rx.recv() => match line {
                Ok(line) => {
                    healthy = true;
                    if !connected {
                        connected = true;
                        state.connected().await;
                    }
                    if incoming.send(format!("{line}\n")).await.is_err() {
                        break Lost { failure: ConnectionFailure::HostClosed, healthy, wake: None };
                    }
                }
                Err(_) => {
                    let failure = match connection.close_reason() {
                        Some(reason) => close_failure(&reason),
                        None => ConnectionFailure::HostClosed,
                    };
                    break Lost { failure, healthy, wake: None };
                }
            },
            wake = outgoing.wake.recv() => match wake {
                Ok(wake @ (Wake::Reconnect | Wake::Park)) => {
                    break Lost { failure: ConnectionFailure::Unreachable(None), healthy, wake: Some(wake) };
                }
                Ok(Wake::Probe) => {}
                Err(_) => break Lost { failure: ConnectionFailure::HostClosed, healthy, wake: None },
            },
        }
    };
    connection.close(0_u32.into(), b"reconnecting");
    reader_task.abort();
    drop(wire_tx);
    if let Ok(unsent) = writer_task.await {
        for line in unsent.into_iter().rev() {
            if subscription_key(&line).is_none() {
                buffered.push_front(line);
            }
        }
    }
    lost
}

async fn park_or_backoff(
    outgoing: &OutgoingReceiver,
    buffered: &mut VecDeque<String>,
    deadline: Option<tokio::time::Instant>,
) -> Option<Wake> {
    loop {
        tokio::select! {
            line = outgoing.recv() => match line {
                Ok(line) => {
                    if subscription_key(&line).is_none() {
                        buffered.push_back(line);
                    }
                }
                Err(_) => return None,
            },
            () = async {
                match deadline {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending().await,
                }
            } => return None,
            wake = outgoing.wake.recv() => match (deadline.is_some(), wake) {
                (true, wake) => return wake.ok(),
                (false, Ok(Wake::Probe | Wake::Park)) => {}
                (false, Ok(Wake::Reconnect) | Err(_)) => return None,
            },
        }
    }
}

async fn parked(
    device: &DeviceIdentity,
    outgoing: &OutgoingReceiver,
    buffered: &mut VecDeque<String>,
) {
    device.close_client().await;
    let _ = park_or_backoff(outgoing, buffered, None).await;
}

fn jitter_sample() -> f64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    f64::from(nanos % 1_000_001) / 1_000_000.
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relay() -> PathInfo {
        PathInfo {
            direct: false,
            relay: Some("https://relay.example/".into()),
            lan: false,
            probing_direct: false,
            unmetered: false,
        }
    }

    fn direct() -> PathInfo {
        PathInfo {
            direct: true,
            relay: None,
            lan: true,
            probing_direct: false,
            unmetered: false,
        }
    }

    #[tokio::test]
    async fn a_path_change_is_published_as_a_new_value_of_the_current_state() {
        let (tx, rx) = async_channel::unbounded();
        let state = StateSender::new(tx);
        state.syncing(direct()).await;
        assert_eq!(
            rx.try_recv(),
            Ok(ConnectionState::Syncing {
                path: Some(direct())
            })
        );
        state.set_path(direct()).await;
        assert!(rx.try_recv().is_err(), "an unchanged path is not repeated");
        state.set_path(relay()).await;
        assert_eq!(
            rx.try_recv(),
            Ok(ConnectionState::Syncing {
                path: Some(relay())
            })
        );
        state.connected().await;
        assert_eq!(
            rx.try_recv(),
            Ok(ConnectionState::Connected {
                path: Some(relay())
            })
        );
        state.set_path(direct()).await;
        assert_eq!(
            rx.try_recv(),
            Ok(ConnectionState::Connected {
                path: Some(direct())
            })
        );
        state
            .send(ConnectionState::Reconnecting {
                attempt: 1,
                reason: None,
            })
            .await
            .unwrap();
        rx.try_recv().unwrap();
        state.set_path(direct()).await;
        assert!(rx.try_recv().is_err(), "a down link has no path");
    }
}

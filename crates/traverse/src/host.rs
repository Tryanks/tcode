use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use iroh::{
    Endpoint, EndpointId, RelayMap, RelayMode, TransportAddr, Watcher as _,
    endpoint::{Connection, SendStream, presets},
    protocol::{AcceptError, ProtocolHandler, Router},
};
use tcode_client::machines::{GroupStanding, MachineStanding};
use tcode_client::pairing::{
    MAX_ADDRS, PairInvite, TRAVERSE_OFF, TRAVERSE_OFFICIAL, encode_secret, pair_url, parse_pair_url,
};
use tcode_protocol::{
    BuildVersion, DeviceAccess, GroupAction, GroupDeviceAccess, GroupDeviceInfo, GroupInfo,
    GroupMachineInfo, Hidden, HostedDevice, HostingAction, HostingState, Inbound, MachineRoles,
    OwnInterfaces, PathInfo, Principal, ProtocolError, SpaceAction, SpaceInfo, TraverseRelayStatus,
    TraverseSourceStatus,
};

use crate::{
    group::{
        ALPN_GROUP, DeviceVersion, GroupLine, GroupMachine, GroupRecord, GroupRejection,
        GroupState, JoiningDevice, JoiningMachine, LeftGroup, MAX_GROUP_LINE, Roster,
    },
    identity::{
        DEVICE_FILE, DeviceGrant, DeviceRecord, HostIdentity, SpaceRecord, constant_time_eq,
        existing_device, now_unix,
    },
    lan,
    manifest::{Manifest, ManifestLoader, ManifestSource, live},
    mux::HostMux,
    runtime::block_on,
    wire::{self, ClientLine, DeviceClaim, HelloRejection, HostLine, LineReader, PairRejection},
};

mod machines;
mod tasks;
use machines::MachineBridge;
use tasks::Tasks;

fn local_device(data_dir: &std::path::Path) -> io::Result<Option<(EndpointId, DeviceClaim)>> {
    existing_device(data_dir)
        .map_err(|error| io::Error::new(error.kind(), format!("{DEVICE_FILE}: {error}")))
}

pub const INVITATION_LIFETIME: Duration = Duration::from_secs(5 * 60);
pub const MAX_PAIRING_FAILURES: u8 = 5;

pub struct HostConfig {
    pub host_name: String,
    pub data_dir: PathBuf,
    pub traverse: Vec<ManifestSource>,
    pub pairing_enabled: bool,
    pub bind_port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invitation {
    pub invite: PairInvite,
    pub expires_at: Instant,
}

impl Invitation {
    pub fn remaining(&self) -> Duration {
        self.expires_at.saturating_duration_since(Instant::now())
    }

    pub fn url(&self) -> String {
        pair_url(&self.invite)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub platform: Option<String>,
    pub created_unix: u64,
    pub access: DeviceAccess,
    pub live: Option<PathInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointAddrSnapshot {
    pub id: String,
    pub relay: Option<String>,
    pub port: u16,
}

struct ActiveInvitation {
    invitation: Invitation,
    failures: u8,
}

struct Broadcaster<T>(Mutex<Vec<async_channel::Sender<T>>>);

impl<T: Clone> Broadcaster<T> {
    fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    fn subscribe(&self) -> async_channel::Receiver<T> {
        let (sender, receiver) = async_channel::unbounded();
        self.0.lock().unwrap().push(sender);
        receiver
    }

    fn send(&self, value: &T) {
        self.0
            .lock()
            .unwrap()
            .retain(|listener| listener.try_send(value.clone()).is_ok());
    }

    fn is_empty(&self) -> bool {
        self.0.lock().unwrap().is_empty()
    }

    fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

struct State {
    identity: HostIdentity,
    invitation: Option<ActiveInvitation>,
    live: HashMap<EndpointId, Vec<Connection>>,
}

struct Shared {
    this: std::sync::Weak<Shared>,
    endpoint: Endpoint,
    mux: HostMux,
    state: Mutex<State>,
    relays: RelayMap,
    manifests: tokio::sync::Mutex<Vec<Option<Arc<Manifest>>>>,
    listeners: Broadcaster<Option<Invitation>>,
    expiry: Mutex<Option<tokio::task::AbortHandle>>,
    traverse: Vec<String>,
    loaders: Vec<ManifestLoader>,
    lookup_checks: Arc<live::LookupChecks>,
    status_changed: Arc<tokio::sync::Notify>,
    status_listeners: Broadcaster<Vec<TraverseSourceStatus>>,
    allow_pairing: bool,
    data_dir: PathBuf,
    group_wake: Arc<tokio::sync::Notify>,
    hosting_changed: Arc<tokio::sync::Notify>,
    hosting_listeners: Broadcaster<HostingState>,
    outbound: Mutex<HashMap<String, Connection>>,
    update: Mutex<tcode_protocol::UpdateWay>,
    own_interfaces: Mutex<OwnInterfaces>,
    #[cfg(feature = "ssh")]
    ssh: Mutex<Option<crate::ssh::Server>>,
    tasks: Tasks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    ThisMachine,
    Device { id: EndpointId, connection: usize },
}

pub struct TraverseHost {
    shared: Arc<Shared>,
    router: Router,
    advertisement: Option<lan::Advertisement>,
}

impl TraverseHost {
    pub fn start(mux: HostMux, config: HostConfig) -> io::Result<TraverseHost> {
        let identity = HostIdentity::load_or_create(&config.data_dir, &config.host_name)?;
        let secret_key = identity.secret_key().clone();
        let traverse = invite_traverse(&config.traverse);
        block_on(async move {
            let loaders: Vec<ManifestLoader> = config
                .traverse
                .iter()
                .map(|source| ManifestLoader::new(source.clone(), &config.data_dir))
                .collect();
            let startups: Vec<_> = loaders
                .iter()
                .map(|loader| {
                    let loader = loader.clone();
                    tokio::spawn(async move { loader.startup().await })
                })
                .collect();
            let mut manifests = Vec::with_capacity(startups.len());
            for (startup, loader) in startups.into_iter().zip(&loaders) {
                manifests.push(match startup.await.map_err(io::Error::other)? {
                    Ok(manifest) => Some(manifest),
                    Err(error) => {
                        log::warn!(
                            "starting without the Traverse manifest from {}: {error}; retrying in the background",
                            loader.source().url()
                        );
                        None
                    }
                });
            }
            let relays = union_relays(&manifests);
            let relay_mode = if loaders.is_empty() {
                RelayMode::Disabled
            } else {
                RelayMode::Custom(relays.clone())
            };
            let build = |ipv6: bool| -> io::Result<iroh::endpoint::Builder> {
                let mut builder =
                    Endpoint::builder(presets::Minimal).relay_mode(relay_mode.clone());
                builder = builder
                    .secret_key(secret_key.clone())
                    .transport_config(wire::transport_config());
                if let Some(port) = config.bind_port {
                    let v4 = std::net::SocketAddr::from((std::net::Ipv4Addr::UNSPECIFIED, port));
                    let v6 = std::net::SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, port));
                    builder = builder
                        .clear_ip_transports()
                        .bind_addr(v4)
                        .map_err(io::Error::other)?;
                    if ipv6 {
                        builder = builder.bind_addr(v6).map_err(io::Error::other)?;
                    }
                }
                Ok(builder)
            };
            let endpoint = match build(true)?.bind().await {
                Ok(endpoint) => endpoint,
                Err(error) if config.bind_port.is_some() => {
                    log::debug!("dual-stack bind failed, trying IPv4 only: {error}");
                    build(false)?.bind().await.map_err(bind_error)?
                }
                Err(error) => return Err(bind_error(error)),
            };
            let status_changed = Arc::new(tokio::sync::Notify::new());
            let lookup_checks = Arc::new(live::LookupChecks::new(status_changed.clone()));
            live::install_lookups(
                &endpoint,
                manifests.iter().flatten().map(AsRef::as_ref),
                Some(&lookup_checks),
                None,
            );
            let advertisement = advertise(&endpoint, &identity.host_name);
            let shared = Arc::new_cyclic(|this| Shared {
                this: this.clone(),
                endpoint: endpoint.clone(),
                mux,
                state: Mutex::new(State {
                    identity,
                    invitation: None,
                    live: HashMap::new(),
                }),
                relays,
                manifests: tokio::sync::Mutex::new(manifests),
                listeners: Broadcaster::new(),
                expiry: Mutex::new(None),
                traverse,
                loaders,
                lookup_checks,
                status_changed,
                status_listeners: Broadcaster::new(),
                allow_pairing: config.pairing_enabled,
                data_dir: config.data_dir.clone(),
                group_wake: Arc::new(tokio::sync::Notify::new()),
                hosting_changed: Arc::new(tokio::sync::Notify::new()),
                hosting_listeners: Broadcaster::new(),
                outbound: Mutex::new(HashMap::new()),
                update: Mutex::new(tcode_protocol::UpdateWay::new(
                    tcode_protocol::UpdateMode::NotifyOnly,
                )),
                own_interfaces: Mutex::new(OwnInterfaces::default()),
                #[cfg(feature = "ssh")]
                ssh: Mutex::new(None),
                tasks: Tasks::new(),
            });
            shared.observe_spaces(&shared.state.lock().unwrap());
            shared.publish_standing(&shared.state.lock().unwrap().identity);
            for (index, loader) in shared.loaders.iter().enumerate() {
                let weak = Arc::downgrade(&shared);
                shared.tasks.spawn(loader.refresh_loop(move |manifest| {
                    let shared = weak.upgrade();
                    async move {
                        let Some(shared) = shared else {
                            return;
                        };
                        if let Some(manifest) = manifest {
                            shared.apply_manifest(index, manifest).await;
                        }
                        shared.status_changed.notify_one();
                    }
                }));
            }
            shared.tasks.spawn(watch_status(Arc::downgrade(&shared)));
            if let Some(link) = shared.mux.machine_link() {
                shared
                    .tasks
                    .spawn(machines::serve_link(Arc::downgrade(&shared), link.serve()));
            }
            shared.tasks.spawn(watch_hosting(Arc::downgrade(&shared)));
            let router = Router::builder(endpoint)
                .accept(wire::ALPN_PAIR, PairHandler(shared.clone()))
                .accept(wire::ALPN_MAIN, MainHandler(shared.clone()))
                .accept(ALPN_GROUP, GroupHandler(shared.clone()))
                .spawn();
            shared.group_wake.notify_one();
            shared.tasks.spawn(group_sync_loop(
                Arc::downgrade(&shared),
                shared.group_wake.clone(),
            ));
            Ok(TraverseHost {
                shared,
                router,
                advertisement,
            })
        })
    }

    pub fn endpoint_id(&self) -> String {
        self.shared.endpoint.id().to_string()
    }

    pub fn wait_online(&self, timeout: Duration) {
        let endpoint = self.shared.endpoint.clone();
        block_on(async move {
            let _ = tokio::time::timeout(timeout, endpoint.online()).await;
        });
    }

    pub fn addr(&self) -> EndpointAddrSnapshot {
        self.shared.snapshot()
    }

    pub fn direct_addrs(&self) -> Vec<std::net::SocketAddr> {
        self.shared.endpoint.addr().ip_addrs().copied().collect()
    }

    pub fn new_invitation(&self) -> Invitation {
        self.shared.mint()
    }

    pub fn invitation(&self) -> Option<(Invitation, Duration)> {
        let addr = self.shared.snapshot();
        let state = self.shared.state.lock().unwrap();
        self.shared.current_invitation(&state, &addr)
    }

    pub fn invitation_events(&self) -> async_channel::Receiver<Option<Invitation>> {
        self.shared.listeners.subscribe()
    }

    pub fn pairing_enabled(&self) -> bool {
        self.shared.allow_pairing && self.shared.state.lock().unwrap().identity.pairing_enabled
    }

    pub fn devices(&self) -> Vec<DeviceInfo> {
        self.shared.devices()
    }

    pub fn version(&self) -> BuildVersion {
        self.shared.version()
    }

    pub fn set_update_way(&self, update: tcode_protocol::UpdateWay) {
        self.hosting_handle().set_update_way(update);
    }

    pub fn revoke(&self, id: &str) -> io::Result<()> {
        self.shared.revoke(id)
    }

    pub fn traverse_status(&self) -> Vec<TraverseSourceStatus> {
        self.shared.traverse_status()
    }

    pub fn traverse_events(&self) -> async_channel::Receiver<Vec<TraverseSourceStatus>> {
        self.shared.status_listeners.subscribe()
    }

    pub fn hosting(&self, action: HostingAction) -> Result<HostingState, ProtocolError> {
        self.shared.hosting(action, Origin::ThisMachine)
    }

    pub fn set_own_interfaces(&self, interfaces: OwnInterfaces) {
        self.hosting_handle().set_own_interfaces(interfaces);
    }

    pub fn hosting_events(&self) -> async_channel::Receiver<HostingState> {
        self.shared.hosting_listeners.subscribe()
    }

    pub fn hosting_handle(&self) -> HostingHandle {
        HostingHandle(self.shared.clone())
    }

    pub fn shutdown(self) {
        drop(self.advertisement);
        self.shared.hosting_listeners.clear();
        if let Some(link) = self.shared.mux.machine_link() {
            link.set_standing(MachineStanding {
                groups: Vec::new(),
                ..link.standing()
            });
        }
        let router = self.router;
        let tasks = self.shared.tasks.clone();
        block_on(async move {
            let _ = router.shutdown().await;
            tasks.end().await;
        });
        drop(self.shared);
    }
}

fn bind_error(error: impl std::error::Error + Send + Sync + 'static) -> io::Error {
    let kind = std::iter::successors(
        Some(&error as &(dyn std::error::Error + 'static)),
        |error| error.source(),
    )
    .find_map(|error| error.downcast_ref::<io::Error>())
    .map_or(io::ErrorKind::Other, io::Error::kind);
    io::Error::new(kind, error)
}

fn bound_port(endpoint: &Endpoint) -> Option<u16> {
    let bound = endpoint.bound_sockets();
    let v4 = bound.iter().find(|addr| addr.is_ipv4());
    let v6 = bound.iter().find(|addr| addr.is_ipv6());
    v4.or(v6).map(|addr| addr.port())
}

fn advertise(endpoint: &Endpoint, host_name: &str) -> Option<lan::Advertisement> {
    let port = bound_port(endpoint)?;
    let ipv6 = endpoint
        .bound_sockets()
        .iter()
        .any(|addr| addr.is_ipv6() && addr.port() == port);
    match lan::Advertisement::start(&endpoint.id(), host_name, port, ipv6, endpoint.watch_addr()) {
        Ok(advertisement) => Some(advertisement),
        Err(error) => {
            log::warn!("not advertising this machine on the LAN: {error}");
            None
        }
    }
}

fn invite_traverse(sources: &[ManifestSource]) -> Vec<String> {
    match sources {
        [] => vec![TRAVERSE_OFF.to_owned()],
        [ManifestSource::Official] => Vec::new(),
        sources => sources.iter().map(source_name).collect(),
    }
}

fn source_name(source: &ManifestSource) -> String {
    match source {
        ManifestSource::Official => TRAVERSE_OFFICIAL.to_owned(),
        ManifestSource::Custom(base) => base.to_string(),
    }
}

pub const STATUS_COALESCE: Duration = Duration::from_secs(1);

async fn watch_status(shared: std::sync::Weak<Shared>) {
    let Some((mut report, mut home, changed)) = shared.upgrade().map(|shared| {
        (
            shared.endpoint.net_report(),
            shared.endpoint.home_relay_status(),
            shared.status_changed.clone(),
        )
    }) else {
        return;
    };
    let mut last = None;
    loop {
        tokio::select! {
            updated = report.updated() => if updated.is_err() { return },
            updated = home.updated() => if updated.is_err() { return },
            () = changed.notified() => {}
        }
        tokio::time::sleep(STATUS_COALESCE).await;
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let status = shared.traverse_status();
        if last.as_ref() != Some(&status) {
            shared.status_listeners.send(&status);
            last = Some(status);
        }
    }
}

pub const HOSTING_COALESCE: Duration = Duration::from_millis(100);

pub(crate) fn same_hosting(a: &HostingState, b: &HostingState) -> bool {
    let HostingState {
        created_space_id: _,
        enabled,
        expires_in_secs: _,
        host_id,
        host_name,
        invite,
        devices,
        spaces,
        traverse: _,
        group,
        roles,
        own_interfaces,
        groups,
    } = a;
    *enabled == b.enabled
        && *host_id == b.host_id
        && *host_name == b.host_name
        && *invite == b.invite
        && *devices == b.devices
        && *spaces == b.spaces
        && *group == b.group
        && *roles == b.roles
        && *own_interfaces == b.own_interfaces
        && *groups == b.groups
}

async fn watch_hosting(shared: std::sync::Weak<Shared>) {
    let Some((mut addr, changed)) = shared
        .upgrade()
        .map(|shared| (shared.endpoint.watch_addr(), shared.hosting_changed.clone()))
    else {
        return;
    };
    let mut last: Option<HostingState> = None;
    loop {
        tokio::select! {
            updated = addr.updated() => if updated.is_err() { return },
            () = changed.notified() => {}
        }
        tokio::time::sleep(HOSTING_COALESCE).await;
        let Some(shared) = shared.upgrade() else {
            return;
        };
        if shared.hosting_listeners.is_empty() {
            last = None;
            continue;
        }
        let Ok(state) = shared.hosting(HostingAction::State, Origin::ThisMachine) else {
            continue;
        };
        if last.as_ref().is_some_and(|last| same_hosting(last, &state)) {
            continue;
        }
        shared.hosting_listeners.send(&state);
        last = Some(state);
    }
}

fn full_device_ids(identity: &HostIdentity) -> Vec<String> {
    identity
        .devices
        .iter()
        .filter(|device| device.access == DeviceGrant::Full)
        .map(|device| device.id.clone())
        .collect()
}

fn union_relays(manifests: &[Option<Arc<Manifest>>]) -> RelayMap {
    let union = RelayMap::empty();
    for map in manifests
        .iter()
        .flatten()
        .map(|manifest| manifest.relay_map())
    {
        for config in map.relays::<Vec<Arc<_>>>() {
            if !union.contains(&config.url) {
                union.insert(config.url.clone(), config);
            }
        }
    }
    union
}

impl Shared {
    async fn apply_manifest(&self, index: usize, manifest: Arc<Manifest>) {
        log::info!("applying a Traverse manifest");
        let mut manifests = self.manifests.lock().await;
        manifests[index] = Some(manifest);
        live::sync_relays(&self.endpoint, &self.relays, &union_relays(&manifests)).await;
        live::install_lookups(
            &self.endpoint,
            manifests.iter().flatten().map(AsRef::as_ref),
            Some(&self.lookup_checks),
            None,
        );
    }

    fn traverse_status(&self) -> Vec<TraverseSourceStatus> {
        let report = self.endpoint.net_report().get();
        let latency = |url: &iroh::RelayUrl| {
            report.as_ref().and_then(|report| {
                report
                    .relay_latency
                    .iter()
                    .filter(|(_, relay, _)| *relay == url)
                    .map(|(_, _, latency)| latency)
                    .min()
            })
        };
        let home = self.endpoint.home_relay_status().get();
        self.loaders
            .iter()
            .map(|loader| {
                let (manifest, status) = loader.status();
                let relays = manifest
                    .iter()
                    .flat_map(|manifest| &manifest.relays)
                    .map(|relay| {
                        let url = iroh::RelayUrl::from(relay.url.clone());
                        let home = home.iter().find(|status| status.url() == &url);
                        TraverseRelayStatus {
                            url: relay.url.to_string(),
                            region: relay.region.clone(),
                            latency_ms: latency(&url)
                                .map(|latency| latency.as_millis().min(u32::MAX.into()) as u32),
                            home: home.is_some(),
                            error: home
                                .filter(|status| !status.is_connected())
                                .and_then(|status| status.last_error())
                                .map(ToString::to_string),
                        }
                    })
                    .collect();
                let lookups = manifest
                    .iter()
                    .flat_map(|manifest| manifest.pkarr_urls())
                    .map(|url| self.lookup_checks.status(url))
                    .collect();
                TraverseSourceStatus {
                    source: source_name(loader.source()),
                    manifest: status,
                    relays,
                    lookups,
                }
            })
            .collect()
    }

    fn mint(&self) -> Invitation {
        let addr = self.snapshot();
        let mut state = self.state.lock().unwrap();
        self.mint_in(&mut state, addr)
    }

    fn mint_in(&self, state: &mut State, addr: EndpointAddrSnapshot) -> Invitation {
        let mut random = [0_u8; tcode_client::pairing::SECRET_BYTES];
        getrandom::fill(&mut random).expect("the OS random source is available");
        let invitation = Invitation {
            invite: PairInvite {
                host_id: addr.id,
                secret: encode_secret(&random),
                space: None,
                group: group_id(&state.identity),
                peer: false,
                traverse: self.traverse.clone(),
                relay: addr.relay,
                port: addr.port,
            },
            expires_at: Instant::now() + INVITATION_LIFETIME,
        };
        state.invitation = Some(ActiveInvitation {
            invitation: invitation.clone(),
            failures: 0,
        });
        let shared = self.this.clone();
        let secret = invitation.invite.secret.clone();
        let expires_at = invitation.expires_at + Duration::from_millis(10);
        let expiry = self.tasks.spawn(async move {
            tokio::time::sleep_until(expires_at.into()).await;
            if let Some(shared) = shared.upgrade() {
                shared.expire(&secret);
            }
        });
        if let Some(previous) = std::mem::replace(&mut *self.expiry.lock().unwrap(), expiry) {
            previous.abort();
        }
        self.notify(Some(invitation.clone()));
        invitation
    }

    fn expire(&self, secret: &str) {
        let mut state = self.state.lock().unwrap();
        let expired = state.invitation.as_ref().is_some_and(|active| {
            active.invitation.invite.secret == secret && active.invitation.remaining().is_zero()
        });
        if expired {
            state.invitation = None;
            self.notify(None);
        }
    }

    fn notify(&self, invitation: Option<Invitation>) {
        self.listeners.send(&invitation);
        self.hosting_changed.notify_one();
    }

    fn revise(&self, identity: &mut HostIdentity) {
        identity.policy_revision += 1;
        self.hosting_changed.notify_one();
    }

    fn publish_standing(&self, identity: &HostIdentity) {
        if let Some(link) = self.mux.machine_link() {
            link.set_standing(MachineStanding {
                roles: identity.roles,
                groups: identity
                    .group
                    .iter()
                    .map(|group| GroupStanding {
                        id: group.state.id.clone(),
                        roles: identity.roles,
                        machines: group
                            .state
                            .member_machines()
                            .map(|machine| machine.id.clone())
                            .collect(),
                    })
                    .collect(),
            });
        }
    }

    fn current_invitation(
        &self,
        state: &State,
        addr: &EndpointAddrSnapshot,
    ) -> Option<(Invitation, Duration)> {
        if !self.allow_pairing || !state.identity.pairing_enabled {
            return None;
        }
        let active = state.invitation.as_ref()?;
        let remaining = active.invitation.remaining();
        if remaining.is_zero() {
            return None;
        }
        let invitation = Invitation {
            invite: PairInvite {
                relay: addr.relay.clone(),
                port: addr.port,
                ..active.invitation.invite.clone()
            },
            expires_at: active.invitation.expires_at,
        };
        Some((invitation, remaining))
    }

    fn snapshot(&self) -> EndpointAddrSnapshot {
        let endpoint = &self.endpoint;
        EndpointAddrSnapshot {
            id: endpoint.id().to_string(),
            relay: endpoint.addr().relay_urls().next().map(ToString::to_string),
            port: bound_port(endpoint).unwrap_or_default(),
        }
    }

    fn mutate_identity<R>(
        &self,
        state: &mut State,
        mutate: impl FnOnce(&mut HostIdentity) -> io::Result<R>,
    ) -> io::Result<R> {
        let previous = state.identity.clone();
        let out = mutate(&mut state.identity)?;
        self.revise(&mut state.identity);
        if let Err(error) = state.identity.save() {
            state.identity = previous;
            return Err(error);
        }
        self.publish_standing(&state.identity);
        Ok(out)
    }

    fn clear_group_membership(
        &self,
        state: &mut State,
        previous: HostIdentity,
        gone: Option<Roster>,
    ) -> io::Result<()> {
        self.forget_group(&mut state.identity);
        self.commit(state, previous)?;
        self.write_local_hosts(gone.map(|mut roster| {
            for machine in &mut roster.machines {
                machine.member = false;
            }
            roster
        }));
        Ok(())
    }

    fn set_pairing_enabled(&self, enabled: bool) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        self.mutate_identity(&mut state, |identity| {
            identity.pairing_enabled = enabled;
            Ok(())
        })?;
        if !enabled && state.invitation.take().is_some() {
            self.notify(None);
        }
        Ok(())
    }

    fn devices(&self) -> Vec<DeviceInfo> {
        let state = self.state.lock().unwrap();
        state
            .identity
            .devices
            .iter()
            .map(|device| DeviceInfo {
                id: device.id.clone(),
                name: device.name.clone(),
                platform: device.platform.clone(),
                created_unix: device.created_unix,
                access: device_access(device),
                live: live_path(&state, &device.id),
            })
            .collect()
    }

    fn spaces(&self, state: &State, addr: &EndpointAddrSnapshot) -> Vec<SpaceInfo> {
        state
            .identity
            .spaces
            .iter()
            .map(|space| SpaceInfo {
                id: space.id.clone(),
                name: space.name.clone(),
                created_unix: space.created_unix,
                project_ids: space.project_ids.clone(),
                link: (self.allow_pairing
                    && state.identity.pairing_enabled
                    && space.link_enabled
                    && space.link_failures < MAX_PAIRING_FAILURES)
                    .then(|| {
                        pair_url(&PairInvite {
                            host_id: addr.id.clone(),
                            secret: space.secret.clone(),
                            space: Some(space.id.clone()),
                            group: None,
                            peer: false,
                            traverse: self.traverse.clone(),
                            relay: addr.relay.clone(),
                            port: addr.port,
                        })
                    }),
                link_enabled: space.link_enabled,
                link_dead: space.link_failures >= MAX_PAIRING_FAILURES,
                policy: space.policy.clone(),
                hidden_from_threads: space.hidden_from_threads,
                members: state
                    .identity
                    .devices
                    .iter()
                    .filter(|device| member_of(device, &space.id))
                    .map(|device| hosted_device(state, device))
                    .collect(),
            })
            .collect()
    }

    fn space_action(&self, action: SpaceAction) -> io::Result<Option<String>> {
        let mut state = self.state.lock().unwrap();
        let mut affected = Vec::new();
        let mut created = None;
        let mut deleted = None;
        self.mutate_identity(&mut state, |identity| {
            match action {
                SpaceAction::Create { name } => {
                    let name = space_name(name)?;
                    let id = uuid::Uuid::new_v4().to_string();
                    identity.spaces.push(SpaceRecord {
                        id: id.clone(),
                        name,
                        created_unix: now_unix(),
                        project_ids: Vec::new(),
                        secret: new_secret(),
                        link_enabled: true,
                        link_failures: 0,
                        policy: tcode_protocol::SpacePolicy::new_space(),
                        hidden_from_threads: false,
                    });
                    created = Some(id);
                }
                SpaceAction::MoveMember {
                    device_id,
                    space_id,
                } => {
                    if !identity.spaces.iter().any(|s| s.id == space_id) {
                        return Err(missing("space"));
                    }
                    let device = identity
                        .devices
                        .iter_mut()
                        .find(|d| d.id == device_id)
                        .ok_or_else(|| missing("device"))?;
                    device.access = DeviceGrant::Spaces(vec![space_id]);
                    affected.push(device_id);
                }
                SpaceAction::RemoveMember {
                    device_id,
                    regenerate_link,
                } => {
                    if regenerate_link {
                        let device = identity
                            .devices
                            .iter()
                            .find(|d| d.id == device_id)
                            .ok_or_else(|| missing("device"))?;
                        let DeviceGrant::Spaces(ids) = &device.access else {
                            return Err(missing("member space"));
                        };
                        let ids = ids.clone();
                        for space in &mut identity.spaces {
                            if ids.contains(&space.id) {
                                space.secret = new_secret();
                                space.link_failures = 0;
                                space.link_enabled = true;
                            }
                        }
                    }
                    identity.remove(&device_id);
                    affected.push(device_id);
                }
                action => {
                    let id = match &action {
                        SpaceAction::Rename { id, .. }
                        | SpaceAction::Delete { id }
                        | SpaceAction::SetProjects { id, .. }
                        | SpaceAction::RegenerateLink { id }
                        | SpaceAction::SetLinkEnabled { id, .. }
                        | SpaceAction::SetPolicy { id, .. }
                        | SpaceAction::SetHiddenFromThreads { id, .. } => id,
                        _ => unreachable!(),
                    };
                    let index = identity
                        .spaces
                        .iter()
                        .position(|s| &s.id == id)
                        .ok_or_else(|| missing("space"))?;
                    if matches!(
                        action,
                        SpaceAction::Rename { .. }
                            | SpaceAction::Delete { .. }
                            | SpaceAction::SetProjects { .. }
                            | SpaceAction::SetPolicy { .. }
                    ) {
                        affected = identity
                            .devices
                            .iter()
                            .filter(|d| member_of(d, id))
                            .map(|d| d.id.clone())
                            .collect();
                    }
                    match action {
                        SpaceAction::Rename { name, .. } => {
                            identity.spaces[index].name = space_name(name)?
                        }
                        SpaceAction::Delete { id } => {
                            deleted = Some(id.clone());
                            identity.spaces.remove(index);
                            identity.devices.retain_mut(|d| match &mut d.access {
                                DeviceGrant::Spaces(ids) => {
                                    ids.retain(|s| s != &id);
                                    !ids.is_empty()
                                }
                                _ => true,
                            });
                        }
                        SpaceAction::SetProjects { project_ids, .. } => {
                            identity.spaces[index].project_ids = project_ids
                        }
                        SpaceAction::RegenerateLink { .. } => {
                            let s = &mut identity.spaces[index];
                            s.secret = new_secret();
                            s.link_failures = 0;
                            s.link_enabled = true;
                        }
                        SpaceAction::SetLinkEnabled { enabled, .. } => {
                            identity.spaces[index].link_enabled = enabled
                        }
                        SpaceAction::SetPolicy { policy, .. } => {
                            identity.spaces[index].policy = policy
                        }
                        SpaceAction::SetHiddenFromThreads { hidden, .. } => {
                            identity.spaces[index].hidden_from_threads = hidden
                        }
                        _ => unreachable!(),
                    }
                }
            }
            Ok(())
        })?;
        for id in affected {
            let code = if state.identity.devices.iter().any(|device| device.id == id) {
                4
            } else {
                3
            };
            close_device(&mut state, &id, code, b"space changed");
        }
        self.observe_spaces(&state);
        if let Some(id) = deleted {
            self.mux.observe(Principal::Space {
                policy_revision: state.identity.policy_revision,
                space_id: id,
                space_name: String::new(),
                project_ids: Vec::new(),
                device_id: String::new(),
                device_name: String::new(),
                policy: tcode_protocol::SpacePolicy::new_space(),
            });
        }
        Ok(created)
    }

    fn observe_spaces(&self, state: &State) {
        for space in &state.identity.spaces {
            self.mux.observe(Principal::Space {
                policy_revision: state.identity.policy_revision,
                space_id: space.id.clone(),
                space_name: space.name.clone(),
                project_ids: space.project_ids.clone(),
                device_id: String::new(),
                device_name: String::new(),
                policy: space.policy.clone(),
            });
        }
    }

    fn principal(&self, remote: EndpointId) -> Result<Principal, HelloRejection> {
        let state = self.state.lock().unwrap();
        let device = state
            .identity
            .devices
            .iter()
            .find(|device| device.id == remote.to_string())
            .ok_or(HelloRejection::Unpaired)?;
        match &device.access {
            DeviceGrant::Full => match state.identity.roles.device_access() {
                GroupDeviceAccess::Operate => Ok(Principal::Full),
                GroupDeviceAccess::View => Ok(Principal::Viewer {
                    device_id: device.id.clone(),
                    device_name: device.name.clone(),
                }),
                GroupDeviceAccess::None => Err(HelloRejection::Closed),
            },
            DeviceGrant::Spaces(ids) => {
                let [id] = ids.as_slice() else {
                    return Err(HelloRejection::Unpaired);
                };
                let space = state
                    .identity
                    .spaces
                    .iter()
                    .find(|space| &space.id == id)
                    .ok_or(HelloRejection::Unpaired)?;
                Ok(Principal::Space {
                    policy_revision: state.identity.policy_revision,
                    space_id: space.id.clone(),
                    space_name: space.name.clone(),
                    project_ids: space.project_ids.clone(),
                    device_id: device.id.clone(),
                    device_name: device.name.clone(),
                    policy: space.policy.clone(),
                })
            }
        }
    }

    fn revoke(&self, id: &str) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        let previous = state.identity.clone();
        let by = self.endpoint.id().to_string();
        if let Some(group) = &mut state.identity.group
            && group
                .state
                .device(id)
                .is_some_and(|device| device.is_member())
        {
            group.state.remove_device(id, &by);
            return self.commit(&mut state, previous).inspect_err(|error| {
                log::error!("could not persist the revocation: {error}");
            });
        }
        let removed = self
            .mutate_identity(&mut state, |identity| Ok(identity.remove(id)))
            .inspect_err(|error| log::error!("could not persist the revocation: {error}"))?;
        if removed {
            close_device(&mut state, id, 3, b"revoked");
        }
        Ok(())
    }

    fn hosting(
        self: &Arc<Self>,
        action: HostingAction,
        origin: Origin,
    ) -> Result<HostingState, ProtocolError> {
        let mut created_space_id = None;
        match action {
            HostingAction::Spaces(action) => {
                created_space_id = self.space_action(action).map_err(|error| {
                    ProtocolError::new("space_update_failed", error.to_string())
                })?;
            }
            HostingAction::State => {}
            HostingAction::SetEnabled(enabled) => {
                self.set_pairing_enabled(enabled).map_err(|error| {
                    ProtocolError::new("pairing_update_failed", error.to_string())
                })?;
                if enabled && self.allow_pairing {
                    self.mint();
                }
            }
            HostingAction::NewInvitation => {
                if self.allow_pairing && self.state.lock().unwrap().identity.pairing_enabled {
                    self.mint();
                }
            }
            HostingAction::RevokeDevice(id) => self.revoke(&id).map_err(revoke_error)?,
            HostingAction::Group(action) => {
                self.group_action(action, origin).map_err(|error| {
                    ProtocolError::new("group_update_failed", error.to_string())
                })?;
            }
            HostingAction::InGroup { .. }
            | HostingAction::SetAccess(_)
            | HostingAction::RevokeInvitation
            | HostingAction::Link { .. } => {
                return Err(ProtocolError::new(
                    ProtocolError::UNSUPPORTED,
                    "this machine does not support that action",
                ));
            }
        }
        let addr = self.snapshot();
        let state = self.state.lock().unwrap();
        let enabled = self.allow_pairing && state.identity.pairing_enabled;
        let (invite, expires_in_secs) = self
            .current_invitation(&state, &addr)
            .map(|(invitation, remaining)| (Some(invitation.url()), remaining.as_secs()))
            .unwrap_or((None, 0));
        Ok(HostingState {
            created_space_id,
            spaces: self.spaces(&state, &addr),
            enabled,
            expires_in_secs,
            host_id: addr.id.clone(),
            host_name: state.identity.host_name.clone(),
            invite,
            devices: state
                .identity
                .devices
                .iter()
                .map(|device| hosted_device(&state, device))
                .collect(),
            traverse: self.traverse_status(),
            group: self.group_info(&state, &addr),
            roles: Some(state.identity.roles),
            own_interfaces: Some(*self.own_interfaces.lock().unwrap()),
            groups: Vec::new(),
        })
    }

    fn pair(
        &self,
        remote: EndpointId,
        secret: &str,
        device: &DeviceClaim,
        space: Option<&str>,
    ) -> HostLine {
        let reject = |reason| HostLine::PairRejected { reason };
        let mut state = self.state.lock().unwrap();
        if !self.allow_pairing || !state.identity.pairing_enabled {
            return reject(PairRejection::Disabled);
        }
        if let Some(space_id) = space {
            let Some(index) = state
                .identity
                .spaces
                .iter()
                .position(|space| space.id == space_id)
            else {
                return reject(PairRejection::SpaceUnavailable);
            };
            let space = &state.identity.spaces[index];
            if !space.link_enabled || space.link_failures >= MAX_PAIRING_FAILURES {
                return reject(PairRejection::SpaceUnavailable);
            }
            if state.identity.is_paired(&remote) {
                return reject(PairRejection::AlreadyMember);
            }
            if !constant_time_eq(space.secret.as_bytes(), secret.as_bytes()) {
                if let Err(error) = self.mutate_identity(&mut state, |identity| {
                    identity.spaces[index].link_failures += 1;
                    Ok(())
                }) {
                    log::error!("could not record the space link failure: {error}");
                    return reject(PairRejection::Busy);
                }
                return reject(PairRejection::Invalid);
            }
            let space_name = space.name.clone();
            let (name, platform) = device.normalized();
            if let Err(error) = self.mutate_identity(&mut state, |identity| {
                identity.admit(&remote, name, platform);
                identity
                    .devices
                    .iter_mut()
                    .find(|d| d.id == remote.to_string())
                    .unwrap()
                    .access = DeviceGrant::Spaces(vec![space_id.into()]);
                Ok(())
            }) {
                log::error!("could not record the space member: {error}");
                return reject(PairRejection::Busy);
            }
            return HostLine::Paired {
                host_name: state.identity.host_name.clone(),
                space_name: Some(space_name),
                group: None,
                groups: Vec::new(),
            };
        }
        if !self.take_invitation(&mut state, secret) {
            return reject(PairRejection::Invalid);
        }
        let (name, platform) = device.normalized();
        let previous = state.identity.clone();
        state.identity.admit(&remote, name, platform);
        self.introduce(&mut state.identity, &remote.to_string());
        if let Err(error) = self.commit(&mut state, previous) {
            log::error!("could not record the paired device: {error}");
            return reject(PairRejection::Busy);
        }
        HostLine::Paired {
            host_name: state.identity.host_name.clone(),
            space_name: None,
            group: roster(&state.identity, &remote.to_string()),
            groups: Vec::new(),
        }
    }

    fn take_invitation(&self, state: &mut State, secret: &str) -> bool {
        match state.invitation.as_mut() {
            None => false,
            Some(active) if active.invitation.remaining().is_zero() => {
                state.invitation = None;
                self.notify(None);
                false
            }
            Some(active) => {
                if constant_time_eq(
                    active.invitation.invite.secret.as_bytes(),
                    secret.as_bytes(),
                ) {
                    state.invitation = None;
                    self.notify(None);
                    true
                } else {
                    active.failures += 1;
                    if active.failures >= MAX_PAIRING_FAILURES {
                        state.invitation = None;
                        self.notify(None);
                    }
                    false
                }
            }
        }
    }

    fn introduce(&self, identity: &mut HostIdentity, id: &str) {
        let by = self.endpoint.id().to_string();
        let Some(group) = &mut identity.group else {
            return;
        };
        let Some(device) = identity
            .devices
            .iter()
            .find(|device| device.id == id && device.access == DeviceGrant::Full)
        else {
            return;
        };
        group
            .state
            .admit_device(id, &device.name, device.platform.as_deref(), &by, None);
    }

    fn commit(&self, state: &mut State, previous: HostIdentity) -> io::Result<()> {
        let local = match local_device(&self.data_dir) {
            Ok(device) => device.map(|(id, _)| id.to_string()),
            Err(error) => {
                state.identity = previous;
                return Err(error);
            }
        };
        let removed = state.identity.apply_group(local.as_deref());
        self.revise(&mut state.identity);
        let machines_before = member_machines(&previous);
        let labels_before = machine_labels(&previous);
        let hidden_before = hidden_machines(&previous);
        let group_before = previous.group.as_ref().map(|group| group.state.clone());
        if let Err(error) = state.identity.save() {
            state.identity = previous;
            return Err(error);
        }
        self.publish_standing(&state.identity);
        for id in &removed {
            close_device(state, id, 3, b"revoked");
        }
        if member_machines(&state.identity) != machines_before
            || hidden_machines(&state.identity) != hidden_before
        {
            for id in full_device_ids(&state.identity) {
                close_device(state, &id, 4, b"group changed");
            }
        }
        if member_machines(&state.identity) != machines_before
            || machine_labels(&state.identity) != labels_before
            || hidden_machines(&state.identity) != hidden_before
        {
            self.write_local_hosts(
                state
                    .identity
                    .group
                    .as_ref()
                    .map(|group| group.state.roster()),
            );
        }
        if state.identity.group.as_ref().map(|group| &group.state) != group_before.as_ref() {
            self.group_wake.notify_one();
        }
        if group_id(&state.identity) != group_id(&previous)
            && state
                .invitation
                .as_ref()
                .is_some_and(|active| !active.invitation.remaining().is_zero())
        {
            let addr = self.snapshot();
            self.mint_in(state, addr);
        }
        Ok(())
    }

    fn write_local_hosts(&self, roster: Option<Roster>) {
        let Some(roster) = roster else {
            crate::hosts::notify(&self.data_dir);
            return;
        };
        match local_device(&self.data_dir) {
            Ok(Some(_)) => {}
            Ok(None) => return,
            Err(error) => {
                log::error!("could not save the group's machines: {error}");
                return;
            }
        }
        let local = self.endpoint.id().to_string();
        if let Err(error) = crate::hosts::update_hosts(&self.data_dir, |hosts| {
            crate::hosts::apply_roster(hosts, &local, Some(&roster), Some(&local));
        }) {
            log::error!("could not save the group's machines: {error}");
        }
    }

    fn admit(&self, connection: &Connection) -> Option<Peer> {
        let remote = connection.remote_id();
        {
            let mut state = self.state.lock().unwrap();
            if state.identity.is_paired(&remote) {
                state
                    .live
                    .entry(remote)
                    .or_default()
                    .push(connection.clone());
                self.hosting_changed.notify_one();
                return Some(Peer::Device);
            }
        }
        self.member_machine(&remote.to_string())
            .map(|name| Peer::Machine { name })
    }

    fn release(&self, connection: &Connection) {
        let mut state = self.state.lock().unwrap();
        if let Some(connections) = state.live.get_mut(&connection.remote_id()) {
            connections.retain(|live| live.stable_id() != connection.stable_id());
            if connections.is_empty() {
                state.live.remove(&connection.remote_id());
            }
        }
        self.hosting_changed.notify_one();
    }

    fn refresh_device(&self, remote: EndpointId, device: &DeviceClaim, peer: &BuildVersion) {
        if !device.is_valid() {
            return;
        }
        let mut state = self.state.lock().unwrap();
        if !state.identity.is_paired(&remote) {
            return;
        }
        let (name, platform) = device.normalized();
        let id = remote.to_string();
        let seen = DeviceVersion {
            app_version: device
                .app_version
                .clone()
                .or_else(|| Some(peer.app_version.clone()))
                .filter(|version| !version.is_empty()),
            protocol_version: peer.protocol_version,
            seen_unix: now_unix(),
        };
        let Some(record) = state.identity.devices.iter().find(|record| record.id == id) else {
            return;
        };
        let renamed = record.name != name || record.platform != platform;
        let rebuilt = record
            .version
            .as_ref()
            .is_none_or(|known| !known.same_build(&seen));
        if renamed
            && let Err(error) = self.mutate_identity(&mut state, |identity| {
                identity.admit(&remote, name, platform);
                Ok(())
            })
        {
            log::warn!("could not record the connecting device's details: {error}");
        }
        if !rebuilt {
            return;
        }
        let previous = state.identity.clone();
        if let Some(record) = state
            .identity
            .devices
            .iter_mut()
            .find(|record| record.id == id)
        {
            record.version = Some(seen.clone());
        }
        if let Some(group) = &mut state.identity.group {
            group.state.saw_device(&id, &seen);
        }
        if let Err(error) = state.identity.save() {
            state.identity = previous;
            log::warn!("could not record the connecting device's version: {error}");
            return;
        }
        self.hosting_changed.notify_one();
        self.group_wake.notify_one();
    }

    fn version(&self) -> BuildVersion {
        BuildVersion::this_build(self.update.lock().unwrap().clone())
    }

    fn host_name(&self) -> String {
        self.state.lock().unwrap().identity.host_name.clone()
    }
}

const GROUP_SYNC_INTERVAL: Duration = Duration::from_secs(5 * 60);
const GROUP_DIAL_BUDGET: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct HostingHandle(Arc<Shared>);

impl HostingHandle {
    pub fn hosting(&self, action: HostingAction) -> Result<HostingState, ProtocolError> {
        self.0.hosting(action, Origin::ThisMachine)
    }

    pub fn set_own_interfaces(&self, interfaces: OwnInterfaces) {
        #[cfg(feature = "native")]
        if interfaces.window {
            crate::native_host::ensure_window_device(&self.0.data_dir);
        }
        *self.0.own_interfaces.lock().unwrap() = interfaces;
        self.0.hosting_changed.notify_one();
        self.0.group_wake.notify_one();
    }

    pub fn set_update_way(&self, update: tcode_protocol::UpdateWay) {
        *self.0.update.lock().unwrap() = update;
        self.0.refresh_this_machine();
        self.0.hosting_changed.notify_one();
    }
}

struct Hints {
    relay: Option<String>,
    addrs: Vec<String>,
}

fn connection_hints(connection: &Connection) -> Hints {
    let mut hints = Hints {
        relay: None,
        addrs: Vec::new(),
    };
    for path in connection.paths().iter() {
        match path.remote_addr() {
            TransportAddr::Ip(addr) if path.is_selected() => hints.addrs.push(addr.to_string()),
            TransportAddr::Relay(url) => hints.relay = Some(url.to_string()),
            _ => {}
        }
    }
    hints
}

fn group_id(identity: &HostIdentity) -> Option<String> {
    identity.group.as_ref().map(|group| group.state.id.clone())
}

fn roster(identity: &HostIdentity, device: &str) -> Option<Roster> {
    let group = identity.group.as_ref()?;
    group
        .state
        .device(device)
        .is_some_and(|device| device.is_member())
        .then(|| group.state.roster())
}

enum Peer {
    Device,
    Machine { name: String },
}

fn machine_labels(identity: &HostIdentity) -> Vec<(String, Option<String>)> {
    identity
        .group
        .iter()
        .flat_map(|group| &group.state.machines)
        .map(|machine| {
            (
                machine.id.clone(),
                machine.label.as_ref().and_then(|label| label.text.clone()),
            )
        })
        .collect()
}

fn hidden_machines(identity: &HostIdentity) -> Vec<(String, Option<Hidden>)> {
    identity
        .group
        .iter()
        .flat_map(|group| &group.state.machines)
        .map(|machine| (machine.id.clone(), machine.hidden))
        .collect()
}

fn machine_label(label: Option<String>) -> io::Result<Option<String>> {
    match label.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(text) if crate::group::valid_name(text) => Ok(Some(text.to_owned())),
        Some(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid machine label",
        )),
    }
}

fn member_machines(identity: &HostIdentity) -> Vec<String> {
    identity
        .group
        .iter()
        .flat_map(|group| group.state.member_machines())
        .map(|machine| machine.id.clone())
        .collect()
}

fn group_name(name: String) -> io::Result<String> {
    if !crate::group::valid_name(&name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid group name",
        ));
    }
    Ok(name.trim().into())
}

fn rejection_error(reason: GroupRejection) -> io::Error {
    let message = match reason {
        GroupRejection::Invalid => "the invitation is wrong, expired or already used",
        GroupRejection::Disabled => "that machine is not accepting new devices",
        GroupRejection::Busy => "that machine could not record the change; try again",
        GroupRejection::NotMember => "that machine is not in this group",
    };
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}

fn run_blocking<F: std::future::Future>(future: F) -> F::Output {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(future)),
        Err(_) => block_on(future),
    }
}

impl Shared {
    fn this_machine(&self, identity: &HostIdentity, addr: &EndpointAddrSnapshot) -> GroupMachine {
        let declared = identity
            .group
            .as_ref()
            .and_then(|group| group.state.machine(&addr.id))
            .and_then(|known| known.hidden);
        let hidden = identity.roles.hidden();
        GroupMachine {
            accepts: Some(identity.accepts()),
            inbound: Some(identity.roles.effective_inbound()),
            hidden: (declared.is_some() || hidden != Hidden::No).then_some(hidden),
            ..GroupMachine::new(
                addr.id.clone(),
                identity.host_name.clone(),
                self.traverse.clone(),
                addr.relay.clone(),
                Vec::new(),
            )
        }
    }

    fn group_info(&self, state: &State, addr: &EndpointAddrSnapshot) -> Option<GroupInfo> {
        let group = state.identity.group.as_ref()?;
        let roles = &state.identity.roles;
        Some(GroupInfo {
            id: group.state.id.clone(),
            name: group.state.name.clone(),
            machines: group
                .state
                .member_machines()
                .map(|machine| GroupMachineInfo {
                    id: machine.id.clone(),
                    name: machine.name.clone(),
                    this_machine: machine.id == addr.id,
                    label: machine.label.as_ref().and_then(|label| label.text.clone()),
                    accepts_threads: machine.accepts.map(|accepts| accepts.threads),
                    accepts_projects: machine.accepts.map(|accepts| accepts.projects),
                    accepts_updates: machine.build.as_ref().map(|build| build.updates),
                    version: machine.build.as_ref().map(|build| build.version.clone()),
                    inbound: machine.inbound,
                    hidden: machine.hidden,
                    device_access: None,
                    icon: None,
                })
                .collect(),
            devices: group
                .state
                .devices
                .iter()
                .filter(|device| device.is_member())
                .map(|device| GroupDeviceInfo {
                    id: device.id.clone(),
                    name: device.name.clone(),
                    platform: device.platform.clone(),
                    brought_by: device.brought_by.clone(),
                    window: device.window,
                })
                .collect(),
            declined: group
                .declined
                .iter()
                .filter_map(|declined| group.state.device(&declined.id))
                .map(|device| HostedDevice {
                    access: DeviceAccess::Full,
                    id: device.id.clone(),
                    name: device.name.clone(),
                    created_unix: device.entry.changed_unix,
                    platform: device.platform.clone(),
                    path: None,
                    app_version: device
                        .version
                        .as_ref()
                        .and_then(|version| version.app_version.clone()),
                    protocol_version: device
                        .version
                        .as_ref()
                        .map(|version| version.protocol_version),
                })
                .collect(),
            accept_threads: roles.takes_threads(),
            accept_projects: roles.takes_projects(),
            accept_updates: roles.accept_updates,
            device_access: roles.device_access(),
            direct: false,
            access: None,
            invitation: None,
        })
    }

    fn roster(&self, device: EndpointId) -> Option<Roster> {
        roster(&self.state.lock().unwrap().identity, &device.to_string())
    }

    fn operates(&self, device: EndpointId) -> bool {
        operates(&self.state.lock().unwrap().identity, &device)
    }

    fn peers(&self) -> Vec<GroupMachine> {
        let id = self.endpoint.id().to_string();
        let state = self.state.lock().unwrap();
        state
            .identity
            .group
            .iter()
            .flat_map(|group| group.state.member_machines())
            .filter(|machine| machine.id != id)
            .cloned()
            .collect()
    }

    fn changed_roles(
        &self,
        action: &GroupAction,
        roles: MachineRoles,
        origin: Origin,
        host: &str,
    ) -> io::Result<Option<MachineRoles>> {
        let remote = origin != Origin::ThisMachine;
        let refused = |message: String| io::Error::new(io::ErrorKind::PermissionDenied, message);
        let unlocked = || {
            if roles.invisible {
                Err(refused(format!(
                    "«{host}» is invisible to the group; turn that off on the machine itself first"
                )))
            } else {
                Ok(())
            }
        };
        let closing = |on: bool, already: bool| {
            if on && !already && remote && !self.own_interfaces.lock().unwrap().any() {
                Err(refused(format!(
                    "«{host}» has no window or browser entry of its own to undo this from"
                )))
            } else {
                Ok(())
            }
        };
        let opening = |off: bool| {
            if off && roles.invisible && remote {
                Err(refused(format!(
                    "«{host}» is invisible to the group; only the machine itself turns that off"
                )))
            } else {
                Ok(())
            }
        };
        Ok(Some(match *action {
            GroupAction::SetInbound(inbound) => {
                unlocked()?;
                MachineRoles { inbound, ..roles }
            }
            GroupAction::SetAcceptThreads(accept) => {
                unlocked()?;
                let inbound = match (accept, roles.inbound) {
                    (false, _) => Inbound::Off,
                    (true, Inbound::Off) => Inbound::Dispatch,
                    (true, Inbound::ReadOnly) => {
                        return Err(refused(format!(
                            "«{host}» lets other machines' threads only read it; change that from a newer Tcode"
                        )));
                    }
                    (true, inbound) => inbound,
                };
                MachineRoles { inbound, ..roles }
            }
            GroupAction::SetListed(listed) => {
                unlocked()?;
                MachineRoles { listed, ..roles }
            }
            GroupAction::SetAcceptProjects(accept_projects) => {
                unlocked()?;
                MachineRoles {
                    accept_projects,
                    ..roles
                }
            }
            GroupAction::SetAcceptUpdates(accept_updates) => {
                unlocked()?;
                MachineRoles {
                    accept_updates,
                    ..roles
                }
            }
            GroupAction::SetViewOnly(view_only) => {
                closing(view_only, roles.view_only)?;
                MachineRoles { view_only, ..roles }
            }
            GroupAction::SetInvisible(invisible) => {
                closing(invisible, roles.invisible)?;
                opening(!invisible)?;
                MachineRoles { invisible, ..roles }
            }
            GroupAction::SetDeviceAccess(access) => {
                let (view_only, invisible) = match access {
                    GroupDeviceAccess::Operate => (false, false),
                    GroupDeviceAccess::View => (true, false),
                    GroupDeviceAccess::None => (roles.view_only, true),
                };
                closing(view_only, roles.view_only)?;
                closing(invisible, roles.invisible)?;
                opening(!invisible)?;
                MachineRoles {
                    view_only,
                    invisible,
                    ..roles
                }
            }
            _ => return Ok(None),
        }))
    }

    fn set_roles(&self, action: &GroupAction, origin: Origin) -> io::Result<bool> {
        let mut state = self.state.lock().unwrap();
        let before = state.identity.roles;
        let host = state.identity.host_name.clone();
        if let Origin::Device { id, .. } = origin
            && !operates(&state.identity, &id)
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("this device no longer operates «{host}»"),
            ));
        }
        let Some(roles) = self.changed_roles(action, before, origin, &host)? else {
            return Ok(false);
        };
        self.mutate_identity(&mut state, |identity| {
            identity.roles = roles;
            Ok(())
        })?;
        if before.device_access() != roles.device_access() {
            let asking = match origin {
                Origin::Device { connection, .. } => Some(connection),
                Origin::ThisMachine => None,
            };
            for id in full_device_ids(&state.identity) {
                close_device_except(&mut state, &id, asking, 5, b"access changed");
            }
        }
        drop(state);
        self.group_wake.notify_one();
        Ok(true)
    }

    fn group_action(self: &Arc<Self>, action: GroupAction, origin: Origin) -> io::Result<()> {
        let action = match action {
            GroupAction::Join {
                link,
                address,
                access: None,
            } => {
                return self.join_group(&link, address.as_deref());
            }
            GroupAction::Leave => return self.leave_group(),
            GroupAction::Join {
                access: Some(_), ..
            }
            | GroupAction::SetAccess(_)
            | GroupAction::Rename { .. }
            | GroupAction::SetIcon { .. }
            | GroupAction::NewInvitation
            | GroupAction::RevokeInvitation
            | GroupAction::Promote { .. }
            | GroupAction::RemoveDevice(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "this machine does not support that action",
                ));
            }
            action => action,
        };
        if self.set_roles(&action, origin)? {
            return Ok(());
        }
        let by = self.endpoint.id().to_string();
        let addr = self.snapshot();
        let mut state = self.state.lock().unwrap();
        let previous = state.identity.clone();
        let mut removed = None;
        let no_group = || io::Error::new(io::ErrorKind::NotFound, "this machine is not in a group");
        match action {
            GroupAction::Create { name } => {
                if state.identity.group.is_some() {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "this machine is already in a group",
                    ));
                }
                let local = local_device(&self.data_dir)?;
                let mut group = GroupState::new(new_secret(), group_name(name)?);
                group.admit_machine(self.this_machine(&state.identity, &addr), &by);
                state.identity.group = Some(GroupRecord {
                    state: group,
                    declined: Vec::new(),
                });
                self.bring_devices(&mut state.identity, local);
            }
            GroupAction::RemoveMachine(machine) => {
                removed = Some(self.remove_machine(&mut state.identity, &machine, &[], &by)?);
            }
            GroupAction::RemoveMachineAndDevices { machine, devices } => {
                removed =
                    Some(self.remove_machine(&mut state.identity, &machine, &devices, &by)?);
            }
            GroupAction::Admit(id) => {
                let group = state.identity.group.as_mut().ok_or_else(no_group)?;
                let device = group
                    .state
                    .device(&id)
                    .filter(|device| device.is_member())
                    .cloned()
                    .ok_or_else(|| missing("group device"))?;
                group.declined.retain(|declined| declined.id != id);
                if !state.identity.devices.iter().any(|record| record.id == id) {
                    state.identity.devices.push(DeviceRecord {
                        id,
                        name: device.name,
                        platform: device.platform,
                        created_unix: now_unix(),
                        access: DeviceGrant::Full,
                        version: device.version,
                    });
                }
            }
            GroupAction::SetLabel { machine, label } => {
                let label = machine_label(label)?;
                let group = state.identity.group.as_mut().ok_or_else(no_group)?;
                if !group.state.set_label(&machine, label, &by) {
                    return Err(missing("machine"));
                }
            }
            _ => unreachable!("joining, leaving and roles are handled above"),
        }
        self.commit(&mut state, previous)?;
        drop(state);
        if let Some(machine) = removed {
            self.tasks.spawn(self.clone().push_removal(machine));
        }
        Ok(())
    }

    fn remove_machine(
        &self,
        identity: &mut HostIdentity,
        machine: &str,
        devices: &[String],
        by: &str,
    ) -> io::Result<GroupMachine> {
        if machine == by {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "leave the group to remove this machine",
            ));
        }
        let group = identity.group.as_mut().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "this machine is not in a group")
        })?;
        let known = group
            .state
            .machine(machine)
            .filter(|known| known.is_member())
            .cloned()
            .ok_or_else(|| missing("machine"))?;
        group.state.remove_machine(machine, by);
        for device in devices {
            if group.state.device(device).is_some_and(|d| d.is_member()) {
                group.state.remove_device(device, by);
            }
        }
        Ok(known)
    }

    fn bring_devices(&self, identity: &mut HostIdentity, local: Option<(EndpointId, DeviceClaim)>) {
        let by = self.endpoint.id().to_string();
        for id in full_device_ids(identity) {
            let Some(device) = identity.devices.iter().find(|device| device.id == id) else {
                continue;
            };
            let (name, platform) = (device.name.clone(), device.platform.clone());
            if let Some(group) = &mut identity.group {
                group
                    .state
                    .admit_device(&id, &name, platform.as_deref(), &by, Some((&by, false)));
            }
        }
        if let Some((id, claim)) = local
            && let Some(group) = &mut identity.group
        {
            let (name, platform) = claim.normalized();
            group.state.admit_device(
                &id.to_string(),
                &name,
                platform.as_deref(),
                &by,
                Some((&by, true)),
            );
        }
    }

    fn join_group(self: &Arc<Self>, link: &str, address: Option<&str>) -> io::Result<()> {
        let invalid =
            |message: &str| io::Error::new(io::ErrorKind::InvalidInput, message.to_owned());
        let invite = parse_pair_url(link)
            .filter(|invite| invite.group.is_some())
            .ok_or_else(|| invalid("not the invitation of a machine in a group"))?;
        let group_id = invite.group.clone().unwrap_or_default();
        let typed: Vec<String> = match address {
            Some(address) => vec![
                std::net::SocketAddr::new(
                    address
                        .trim()
                        .parse()
                        .map_err(|_| invalid("invalid address"))?,
                    invite.port,
                )
                .to_string(),
            ],
            None => Vec::new(),
        };
        let id = self.endpoint.id().to_string();
        if invite.host_id == id {
            return Err(invalid("that is this machine's own invitation"));
        }
        let addr = self.snapshot();
        let joining = {
            let state = self.state.lock().unwrap();
            if state.identity.group.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "this machine is already in a group",
                ));
            }
            let mut brought: Vec<JoiningDevice> = state
                .identity
                .devices
                .iter()
                .filter(|device| device.access == DeviceGrant::Full)
                .map(|device| JoiningDevice {
                    id: device.id.clone(),
                    name: device.name.clone(),
                    platform: device.platform.clone(),
                    window: false,
                })
                .collect();
            if let Some((device_id, claim)) = local_device(&self.data_dir)? {
                let (name, platform) = claim.normalized();
                brought.push(JoiningDevice {
                    id: device_id.to_string(),
                    name,
                    platform,
                    window: true,
                });
            }
            let this = self.this_machine(&state.identity, &addr);
            JoiningMachine {
                name: this.name,
                traverse: this.traverse,
                relay: this.relay,
                addrs: this.addrs,
                devices: brought,
                hidden: Some(state.identity.roles.hidden()),
            }
        };
        let sent: Vec<String> = joining
            .devices
            .iter()
            .filter(|device| !device.window)
            .map(|device| device.id.clone())
            .collect();
        let line = GroupLine::Join {
            group: group_id.clone(),
            secret: invite.secret.clone(),
            machine: joining,
        };
        let (reply, hints) =
            run_blocking(self.dial_group(&invite.host_id, invite.relay.as_deref(), &typed, &line))
                .map_err(|error| match error.kind() {
                    io::ErrorKind::AddrNotAvailable => invalid(
                        "could not find that machine from its invitation; enter its IP address",
                    ),
                    _ => error,
                })?;
        let joined = match reply {
            GroupLine::Joined { state } => state,
            GroupLine::Rejected { reason } => return Err(rejection_error(reason)),
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unexpected group reply {other:?}"),
                ));
            }
        };
        let mut state = self.state.lock().unwrap();
        if state.identity.group.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "this machine is already in a group",
            ));
        }
        let previous = state.identity.clone();
        let mut joined = GroupState::adopt(joined, &id, &invite.host_id);
        joined.learn_hints(&invite.host_id, hints.relay, hints.addrs);
        let paired = full_device_ids(&state.identity);
        for device in sent.iter().filter(|device| !paired.contains(device)) {
            if joined.device(device).is_some_and(|known| known.is_member()) {
                joined.remove_device(device, &id);
            }
        }
        for device in &state.identity.devices {
            if paired.contains(&device.id)
                && !sent.contains(&device.id)
                && joined.device(&device.id).is_none()
            {
                joined.admit_device(
                    &device.id,
                    &device.name,
                    device.platform.as_deref(),
                    &id,
                    Some((&id, false)),
                );
            }
        }
        if let Some(index) = state
            .identity
            .left
            .iter()
            .position(|left| left.id == joined.id)
        {
            joined.rejoin(state.identity.left.remove(index), &id);
        }
        state.identity.group = Some(GroupRecord {
            state: joined,
            declined: Vec::new(),
        });
        self.commit(&mut state, previous)
    }

    fn leave_group(self: &Arc<Self>) -> io::Result<()> {
        let id = self.endpoint.id().to_string();
        let (leaving, peers) = {
            let mut state = self.state.lock().unwrap();
            let Some(group) = &state.identity.group else {
                return Ok(());
            };
            let mut leaving = group.state.clone();
            leaving.remove_machine(&id, &id);
            let peers: Vec<GroupMachine> = group
                .state
                .member_machines()
                .filter(|machine| machine.id != id)
                .cloned()
                .collect();
            let previous = state.identity.clone();
            let gone = leaving.roster();
            self.leave_record(&mut state.identity, &leaving, &id);
            self.clear_group_membership(&mut state, previous, Some(gone))?;
            (leaving, peers)
        };
        run_blocking(async {
            let line = GroupLine::Sync { state: leaving };
            let tells: Vec<_> = peers
                .into_iter()
                .map(|peer| {
                    let shared = self.clone();
                    let line = line.clone();
                    tokio::spawn(async move {
                        let told = shared
                            .dial_group(&peer.id, peer.relay.as_deref(), &peer.addrs, &line)
                            .await;
                        if let Err(error) = told {
                            log::debug!("could not tell {} this machine left: {error}", peer.id);
                        }
                    })
                })
                .collect();
            for tell in tells {
                let _ = tell.await;
            }
        });
        Ok(())
    }

    fn leave_record(&self, identity: &mut HostIdentity, group: &GroupState, id: &str) {
        let Some(left) = LeftGroup::new(group, id) else {
            return;
        };
        identity.left.retain(|left| left.id != group.id);
        identity.left.push(left);
    }

    fn forget_group(&self, identity: &mut HostIdentity) {
        identity.group = None;
    }

    async fn dial_group(
        &self,
        id: &str,
        relay: Option<&str>,
        addrs: &[String],
        line: &GroupLine,
    ) -> io::Result<(GroupLine, Hints)> {
        let addr = crate::client::dial_addr(id, relay, addrs)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid machine id"))?;
        let exchange = async {
            let connection = self
                .endpoint
                .connect(addr, ALPN_GROUP)
                .await
                .map_err(|error| {
                    let kind = match error {
                        iroh::endpoint::ConnectError::Connect {
                            source: iroh::endpoint::ConnectWithOptsError::NoAddress { .. },
                            ..
                        } => io::ErrorKind::AddrNotAvailable,
                        _ => io::ErrorKind::Other,
                    };
                    io::Error::new(kind, format!("{error:#}"))
                })?;
            let (mut send, recv) = connection.open_bi().await.map_err(io::Error::other)?;
            wire::finish_line(&mut send, line).await?;
            let mut reader = wire::reader(recv);
            let reply = wire::read_control_within::<GroupLine>(&mut reader, MAX_GROUP_LINE).await;
            let hints = connection_hints(&connection);
            connection.close(0_u32.into(), b"done");
            Ok((reply?, hints))
        };
        tokio::time::timeout(GROUP_DIAL_BUDGET, exchange)
            .await
            .map_err(|_| timed_out("group exchange"))?
    }

    async fn sync_with(self: Arc<Self>, peer: GroupMachine) {
        let Some(ours) = self
            .state
            .lock()
            .unwrap()
            .identity
            .group
            .as_ref()
            .map(|group| group.state.clone())
        else {
            return;
        };
        let line = GroupLine::Sync { state: ours };
        match self
            .dial_group(&peer.id, peer.relay.as_deref(), &peer.addrs, &line)
            .await
        {
            Ok((GroupLine::Sync { state }, hints)) => {
                let mut guard = self.state.lock().unwrap();
                if let Err(error) = self.absorb(&mut guard, &peer.id, state, hints) {
                    log::warn!("could not record the group state from {}: {error}", peer.id);
                }
            }
            Ok((reply, _)) => log::debug!("group member {} answered {reply:?}", peer.id),
            Err(error) => log::debug!("could not reach group member {}: {error}", peer.id),
        }
    }

    async fn push_removal(self: Arc<Self>, peer: GroupMachine) {
        let Some(told) = self
            .state
            .lock()
            .unwrap()
            .identity
            .group
            .as_ref()
            .and_then(|group| {
                let unknown = GroupState::new(group.state.id.clone(), group.state.name.clone());
                group.state.told_to_removed(&peer.id, &unknown)
            })
        else {
            return;
        };
        let devices = GroupState {
            machines: Vec::new(),
            ..told.clone()
        };
        let lines = (!devices.devices.is_empty())
            .then_some(devices)
            .into_iter()
            .chain([told]);
        for state in lines {
            let line = GroupLine::Sync { state };
            if let Err(error) = self
                .dial_group(&peer.id, peer.relay.as_deref(), &peer.addrs, &line)
                .await
            {
                log::debug!("could not tell {} it was removed: {error}", peer.id);
                return;
            }
        }
    }

    fn absorb(
        &self,
        state: &mut State,
        peer: &str,
        theirs: GroupState,
        hints: Hints,
    ) -> io::Result<()> {
        let id = self.endpoint.id().to_string();
        let Some(group) = &state.identity.group else {
            return Ok(());
        };
        if theirs.id != group.state.id {
            return Ok(());
        }
        let local = local_device(&self.data_dir)?.map(|(device, _)| device.to_string());
        let previous = state.identity.clone();
        let Some(group) = &mut state.identity.group else {
            return Ok(());
        };
        let changed = group.state.merge(theirs, &id);
        let hinted = group.state.learn_hints(peer, hints.relay, hints.addrs);
        if !group.state.is_member_machine(&id) {
            let gone = group.state.clone();
            let revoked = state.identity.apply_group(local.as_deref());
            self.leave_record(&mut state.identity, &gone, &id);
            self.clear_group_membership(state, previous, Some(gone.roster()))?;
            for device in revoked {
                close_device(state, &device, 3, b"revoked");
            }
            return Ok(());
        }
        if changed {
            self.commit(state, previous)
        } else if hinted {
            state
                .identity
                .save()
                .inspect_err(|_| state.identity = previous)
        } else {
            Ok(())
        }
    }

    fn refresh_this_machine(&self) {
        let addr = self.snapshot();
        let mut state = self.state.lock().unwrap();
        let this = self.this_machine(&state.identity, &addr);
        let Some(group) = &state.identity.group else {
            return;
        };
        let Some(known) = group.state.machine(&this.id) else {
            return;
        };
        if !known.is_member() {
            return;
        }
        let version = self.version();
        let updates = state.identity.roles.remote_updates();
        let build_current = known
            .build
            .as_ref()
            .is_some_and(|build| build.version == version && build.updates == updates);
        let previous = state.identity.clone();
        let Some(group) = &mut state.identity.group else {
            return;
        };
        let rebuilt = !build_current && group.state.set_build(&this.id, version, updates);
        let updated = group.state.update_own(&this);
        let window = match local_device(&self.data_dir) {
            Ok(Some((id, claim))) if group.state.device(&id.to_string()).is_none() => {
                let (name, platform) = claim.normalized();
                group.state.admit_device(
                    &id.to_string(),
                    &name,
                    platform.as_deref(),
                    &this.id,
                    Some((&this.id, true)),
                );
                true
            }
            Ok(_) => false,
            Err(error) => {
                log::warn!("could not read this window's device identity: {error}");
                false
            }
        };
        if (rebuilt || updated || window)
            && let Err(error) = self.commit(&mut state, previous)
        {
            log::warn!("could not record this machine's group entry: {error}");
        }
    }

    fn accept_join(
        &self,
        remote: &str,
        group_id: &str,
        secret: &str,
        machine: JoiningMachine,
        hints: Hints,
    ) -> GroupLine {
        let rejected = |reason| GroupLine::Rejected { reason };
        let by = self.endpoint.id().to_string();
        let mut state = self.state.lock().unwrap();
        let Some(record) = &state.identity.group else {
            return rejected(GroupRejection::NotMember);
        };
        if record.state.id != group_id || remote == by || !machine.is_valid() {
            return rejected(GroupRejection::NotMember);
        }
        if !self.allow_pairing || !state.identity.pairing_enabled {
            return rejected(GroupRejection::Disabled);
        }
        if !self.take_invitation(&mut state, secret) {
            return rejected(GroupRejection::Invalid);
        }
        let previous = state.identity.clone();
        let Some(group) = &mut state.identity.group else {
            return rejected(GroupRejection::NotMember);
        };
        let mut addrs = machine.addrs.clone();
        for addr in hints.addrs {
            if !addrs.contains(&addr) {
                addrs.insert(0, addr);
            }
        }
        addrs.truncate(MAX_ADDRS);
        group.state.admit_machine(
            GroupMachine::new(
                remote.to_owned(),
                machine.name.trim().to_owned(),
                machine.traverse.clone(),
                machine.relay.clone().or(hints.relay),
                addrs,
            ),
            &by,
        );
        group.state.declare_hidden(remote, machine.hidden);
        for device in &machine.devices {
            if group.state.device(&device.id).is_some() {
                continue;
            }
            group.state.admit_device(
                &device.id,
                device.name.trim(),
                device.platform.as_deref(),
                &by,
                Some((remote, device.window)),
            );
        }
        if let Err(error) = self.commit(&mut state, previous) {
            log::error!("could not record the joining machine: {error}");
            return rejected(GroupRejection::Busy);
        }
        match &state.identity.group {
            Some(group) => GroupLine::Joined {
                state: group.state.clone(),
            },
            None => rejected(GroupRejection::Busy),
        }
    }

    fn tell_removed(&self, state: &mut State, remote: &str, theirs: &GroupState) -> GroupLine {
        let by = self.endpoint.id().to_string();
        let previous = state.identity.clone();
        let Some(group) = &mut state.identity.group else {
            return GroupLine::Rejected {
                reason: GroupRejection::NotMember,
            };
        };
        if group.state.reassert_removals(theirs, &by)
            && let Err(error) = self.commit(state, previous)
        {
            log::error!("could not record the removal told to {remote}: {error}");
        }
        state
            .identity
            .group
            .as_ref()
            .and_then(|group| group.state.told_to_removed(remote, theirs))
            .map_or(
                GroupLine::Rejected {
                    reason: GroupRejection::NotMember,
                },
                |told| GroupLine::Sync { state: told },
            )
    }

    fn accept_sync(&self, remote: &str, theirs: GroupState, hints: Hints) -> GroupLine {
        let rejected = |reason| GroupLine::Rejected { reason };
        let mut state = self.state.lock().unwrap();
        let current = state
            .identity
            .group
            .as_ref()
            .filter(|group| group.state.id == theirs.id);
        let Some(group) = current else {
            let left = state.identity.left.iter().find(|left| left.id == theirs.id);
            return match left {
                Some(left) => GroupLine::Sync { state: left.told() },
                None => rejected(GroupRejection::NotMember),
            };
        };
        if !group.state.is_member_machine(remote) {
            return self.tell_removed(&mut state, remote, &theirs);
        }
        if let Err(error) = self.absorb(&mut state, remote, theirs, hints) {
            log::error!("could not record the group state from {remote}: {error}");
            return rejected(GroupRejection::Busy);
        }
        match &state.identity.group {
            Some(group) => GroupLine::Sync {
                state: group.state.clone(),
            },
            None => rejected(GroupRejection::NotMember),
        }
    }
}

async fn group_sync_loop(shared: std::sync::Weak<Shared>, wake: Arc<tokio::sync::Notify>) {
    loop {
        tokio::select! {
            () = wake.notified() => {}
            () = tokio::time::sleep(GROUP_SYNC_INTERVAL) => {}
        }
        let Some(shared) = shared.upgrade() else {
            return;
        };
        shared.refresh_this_machine();
        let (done, rounds) = async_channel::bounded::<()>(1);
        for peer in shared.peers() {
            let (round, done) = (shared.clone().sync_with(peer), done.clone());
            shared.tasks.spawn(async move {
                round.await;
                drop(done);
            });
        }
        drop((shared, done));
        let _ = rounds.recv().await;
    }
}

fn new_secret() -> String {
    let mut random = [0_u8; tcode_client::pairing::SECRET_BYTES];
    getrandom::fill(&mut random).expect("the OS random source is available");
    encode_secret(&random)
}

fn space_name(name: String) -> io::Result<String> {
    if name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid space name",
        ));
    }
    Ok(name.trim().into())
}

fn missing(kind: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("unknown {kind}"))
}

fn member_of(device: &DeviceRecord, space: &str) -> bool {
    matches!(&device.access, DeviceGrant::Spaces(ids) if ids.iter().any(|id| id == space))
}

fn device_access(device: &DeviceRecord) -> DeviceAccess {
    match &device.access {
        DeviceGrant::Full => DeviceAccess::Full,
        DeviceGrant::Spaces(ids) => DeviceAccess::Space {
            space_id: ids.first().cloned().unwrap_or_default(),
        },
    }
}

fn live_path(state: &State, id: &str) -> Option<PathInfo> {
    id.parse::<EndpointId>()
        .ok()
        .and_then(|id| state.live.get(&id))
        .and_then(|connections| connections.first())
        .map(path_info)
}

fn hosted_device(state: &State, device: &DeviceRecord) -> HostedDevice {
    let version = DeviceVersion::newer(
        device.version.clone(),
        state
            .identity
            .group
            .as_ref()
            .and_then(|group| group.state.device(&device.id))
            .and_then(|known| known.version.clone()),
    );
    HostedDevice {
        app_version: version
            .as_ref()
            .and_then(|version| version.app_version.clone()),
        protocol_version: version.as_ref().map(|version| version.protocol_version),
        access: device_access(device),
        id: device.id.clone(),
        name: device.name.clone(),
        created_unix: device.created_unix,
        platform: device.platform.clone(),
        path: live_path(state, &device.id),
    }
}

fn close_device(state: &mut State, id: &str, code: u32, reason: &[u8]) {
    close_device_except(state, id, None, code, reason);
}

fn close_device_except(state: &mut State, id: &str, kept: Option<usize>, code: u32, reason: &[u8]) {
    let Ok(id) = id.parse::<EndpointId>() else {
        return;
    };
    let connections = state.live.remove(&id).unwrap_or_default();
    let (kept, closed): (Vec<_>, Vec<_>) = connections
        .into_iter()
        .partition(|connection| Some(connection.stable_id()) == kept);
    for connection in closed {
        log::info!(
            "closing a connection of {id}: {}",
            String::from_utf8_lossy(reason)
        );
        connection.close(code.into(), reason);
    }
    if !kept.is_empty() {
        state.live.insert(id, kept);
    }
}

fn operates(identity: &HostIdentity, device: &EndpointId) -> bool {
    let device = device.to_string();
    identity
        .devices
        .iter()
        .any(|known| known.id == device && known.access == DeviceGrant::Full)
        && identity.roles.device_access() == GroupDeviceAccess::Operate
}

pub(crate) fn revoke_error(error: io::Error) -> ProtocolError {
    ProtocolError {
        code: "revoke_failed".into(),
        message: format!(
            "the machine could not record the revocation; the device is still paired: {error}"
        ),
    }
}

pub(crate) fn path_info(connection: &Connection) -> PathInfo {
    let paths = connection.paths();
    let selected = paths
        .iter()
        .find(|path| path.is_selected())
        .or_else(|| paths.iter().next());
    let direct_open = paths
        .iter()
        .any(|path| matches!(path.remote_addr(), TransportAddr::Ip(_)));
    match selected.map(|path| path.remote_addr().clone()) {
        Some(TransportAddr::Ip(addr)) => PathInfo {
            direct: true,
            relay: None,
            lan: on_own_network(addr.ip()),
            probing_direct: false,
        },
        Some(TransportAddr::Relay(url)) => PathInfo {
            direct: false,
            relay: Some(url.to_string()),
            lan: false,
            probing_direct: direct_open,
        },
        _ => PathInfo {
            direct: false,
            relay: None,
            lan: false,
            probing_direct: direct_open,
        },
    }
}

fn on_own_network(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
        std::net::IpAddr::V6(ip) => {
            ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_loopback()
        }
    }
}

macro_rules! impl_debug_handler {
    ($($name:ident)*) => {
        $(
            #[derive(Clone)]
            struct $name(Arc<Shared>);
            impl std::fmt::Debug for $name {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str(stringify!($name))
                }
            }
        )*
    };
}

impl_debug_handler!(PairHandler GroupHandler MainHandler);

async fn finish_control_bi<T: serde::Serialize>(
    connection: &Connection,
    mut send: SendStream,
    reply: &T,
) -> Result<(), AcceptError> {
    wire::finish_line(&mut send, reply).await?;
    let _ = tokio::time::timeout(wire::CONTROL_TIMEOUT, connection.closed()).await;
    connection.close(0_u32.into(), b"done");
    Ok(())
}

async fn accept_control_bi<T: serde::de::DeserializeOwned, R: serde::Serialize>(
    connection: &Connection,
    label: &str,
    max: usize,
    handle: impl FnOnce(T) -> R,
) -> Result<(), AcceptError> {
    let (send, recv) = tokio::time::timeout(wire::CONTROL_TIMEOUT, connection.accept_bi())
        .await
        .map_err(|_| AcceptError::from_err(timed_out(label)))??;
    let mut reader = wire::reader(recv);
    let line = match wire::read_control_within::<T>(&mut reader, max).await {
        Ok(line) => line,
        Err(error) => {
            log::warn!(
                "closing {} after an unreadable {label} line: {error}",
                connection.remote_id()
            );
            connection.close(2_u32.into(), b"protocol");
            return Err(AcceptError::from_err(error));
        }
    };
    finish_control_bi(connection, send, &handle(line)).await
}

impl ProtocolHandler for PairHandler {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let remote = connection.remote_id();
        accept_control_bi(
            &connection,
            "pairing stream",
            wire::MAX_CONTROL_LINE,
            |line: ClientLine| match line {
                ClientLine::Pair {
                    secret,
                    device,
                    space,
                } if device.is_valid()
                    && space
                        .as_deref()
                        .is_none_or(tcode_client::pairing::valid_space_id) =>
                {
                    self.0.pair(remote, &secret, &device, space.as_deref())
                }
                _ => HostLine::Refused {
                    reason: "expected a pair line".into(),
                },
            },
        )
        .await
    }
}

impl ProtocolHandler for GroupHandler {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let remote = connection.remote_id().to_string();
        let hints = connection_hints(&connection);
        accept_control_bi(
            &connection,
            "group stream",
            MAX_GROUP_LINE,
            |line: GroupLine| match line {
                GroupLine::Join {
                    group,
                    secret,
                    machine,
                } => self.0.accept_join(&remote, &group, &secret, machine, hints),
                GroupLine::Sync { state } => self.0.accept_sync(&remote, state, hints),
                _ => GroupLine::Rejected {
                    reason: GroupRejection::NotMember,
                },
            },
        )
        .await
    }
}

impl ProtocolHandler for MainHandler {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let shared = self.0.clone();
        let peer = shared.admit(&connection);
        if let Some(Peer::Machine { name }) = peer {
            let bridge = Arc::new(MachineBridge::attach(
                &shared,
                connection.remote_id().to_string(),
                name,
            ));
            serve_streams(&shared, &connection, Some(bridge)).await;
            return Ok(());
        }
        if peer.is_none() {
            if let Ok(Ok((mut send, recv))) =
                tokio::time::timeout(wire::CONTROL_TIMEOUT, connection.accept_bi()).await
            {
                let mut reader = wire::reader(recv);
                let _ = wire::read_control::<ClientLine>(&mut reader).await;
                let _ = wire::write_line(
                    &mut send,
                    &HostLine::HelloRejected {
                        reason: HelloRejection::Unpaired,
                        version: None,
                    },
                )
                .await;
                let _ = send.finish();
                let _ = tokio::time::timeout(wire::CONTROL_TIMEOUT, connection.closed()).await;
            }
            connection.close(1_u32.into(), b"unpaired");
            return Ok(());
        }
        let _released = Release {
            shared: shared.clone(),
            connection: connection.clone(),
        };
        serve_streams(&shared, &connection, None).await;
        Ok(())
    }
}

async fn serve_streams(
    shared: &Arc<Shared>,
    connection: &Connection,
    machine: Option<Arc<MachineBridge>>,
) {
    let policy = tcode_client::attachment::AttachmentPolicy::network();
    let hello_done = Arc::new(AtomicBool::new(false));
    let principal = Arc::new(Mutex::new(None));
    let tunnels = Arc::new(AtomicUsize::new(0));
    let mut paths = connection.path_events();
    loop {
        let accepted = tokio::select! {
            accepted = connection.accept_bi() => accepted,
            Some(_) = futures_lite::StreamExt::next(&mut paths) => {
                shared.hosting_changed.notify_one();
                continue;
            }
            _ = connection.closed() => break,
        };
        let Ok((send, recv)) = accepted else {
            break;
        };
        let stream = StreamTask {
            shared: shared.clone(),
            connection: connection.clone(),
            policy,
            hello_done: hello_done.clone(),
            principal: principal.clone(),
            tunnels: tunnels.clone(),
            machine: machine.clone(),
        };
        let remote = connection.remote_id();
        shared.tasks.spawn(async move {
            match stream.run(send, wire::reader(recv)).await {
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::InvalidData | io::ErrorKind::ConnectionAborted
                    ) =>
                {
                    log::warn!("closed the main stream of {remote}: {error}");
                }
                Err(error) => log::debug!("main stream ended: {error}"),
                Ok(()) => {}
            }
        });
    }
}

struct Release {
    shared: Arc<Shared>,
    connection: Connection,
}

impl Drop for Release {
    fn drop(&mut self) {
        self.shared.release(&self.connection);
    }
}

struct StreamTask {
    policy: tcode_client::attachment::AttachmentPolicy,
    shared: Arc<Shared>,
    connection: Connection,
    hello_done: Arc<AtomicBool>,
    principal: Arc<Mutex<Option<Principal>>>,
    tunnels: Arc<AtomicUsize>,
    machine: Option<Arc<MachineBridge>>,
}

struct TunnelSlot(Arc<AtomicUsize>);

impl TunnelSlot {
    fn take(tunnels: &Arc<AtomicUsize>) -> Option<Self> {
        if tunnels.fetch_add(1, Ordering::AcqRel) >= wire::MAX_TUNNELS {
            tunnels.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        Some(Self(tunnels.clone()))
    }
}

impl Drop for TunnelSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl StreamTask {
    fn admit(
        &self,
        allowed: impl FnOnce(&tcode_protocol::SpacePolicy) -> bool,
        refused: &'static str,
    ) -> Result<(), &'static str> {
        match &*self.principal.lock().unwrap() {
            None => Err("hello required"),
            Some(Principal::Full) => Ok(()),
            Some(Principal::Space { policy, .. }) if allowed(policy) => Ok(()),
            Some(Principal::Space { .. }) => Err(refused),
            Some(Principal::Viewer { .. }) => Err(VIEW_ONLY),
            Some(Principal::Machine { .. }) => Err(MACHINE_STREAMS),
        }
    }

    async fn run(&self, mut send: SendStream, mut reader: LineReader) -> io::Result<()> {
        let first = wire::read_first::<ClientLine>(&mut reader, wire::MAX_CONTROL_LINE).await?;
        if let Some(bridge) = &self.machine {
            return match first {
                ClientLine::Machine {
                    protocol_version,
                    version,
                    group: _,
                } => {
                    let peer = wire::peer_version(protocol_version, version);
                    self.serve_machine(bridge, peer, send, reader).await
                }
                ClientLine::Update { request } => self.serve_update(request, send).await,
                ClientLine::Unknown => refuse(send, UNKNOWN_LINE).await,
                _ => refuse(send, MACHINE_STREAMS).await,
            };
        }
        match first {
            ClientLine::Hello {
                protocol_version,
                device,
                version,
            } => {
                let peer = wire::peer_version(protocol_version, version);
                let ours = self.shared.version();
                self.shared
                    .refresh_device(self.connection.remote_id(), &device, &peer);
                let principal = match self.shared.principal(self.connection.remote_id()) {
                    Ok(principal) => principal,
                    Err(reason) => {
                        return wire::finish_line(
                            &mut send,
                            &HostLine::HelloRejected {
                                reason,
                                version: None,
                            },
                        )
                        .await;
                    }
                };
                if !ours.connects_with(&peer) {
                    return wire::finish_line(
                        &mut send,
                        &HostLine::HelloRejected {
                            reason: HelloRejection::Protocol,
                            version: Some(ours),
                        },
                    )
                    .await;
                }
                if self.hello_done.swap(true, Ordering::AcqRel) {
                    return refuse(send, "one main stream per connection").await;
                }
                *self.principal.lock().unwrap() = Some(principal.clone());
                let group = matches!(principal, Principal::Full | Principal::Viewer { .. })
                    .then(|| self.shared.roster(self.connection.remote_id()))
                    .flatten();
                wire::write_line(
                    &mut send,
                    &HostLine::HelloOk {
                        host_name: self.shared.host_name(),
                        protocol_version: tcode_protocol::PROTOCOL_VERSION,
                        group,
                        groups: Vec::new(),
                        version: Some(ours),
                    },
                )
                .await?;
                self.bridge(send, reader, principal).await
            }
            ClientLine::Connect { host, port } => {
                if let Err(reason) = self.admit(
                    |policy| policy.preview,
                    "this space does not allow Preview tunnels",
                ) {
                    return refuse(send, reason).await;
                }
                if !wire::valid_tunnel_target(&host, port) {
                    return refuse(send, "invalid tunnel target").await;
                }
                let Some(_slot) = TunnelSlot::take(&self.tunnels) else {
                    return refuse(send, "too many tunnels").await;
                };
                crate::tunnel::serve(send, reader, &host, port).await
            }
            ClientLine::Ssh => {
                if let Err(reason) = self.admit(
                    |policy| policy.editor,
                    "this space does not allow opening its projects in an editor",
                ) {
                    return refuse(send, reason).await;
                }
                let Some(_slot) = TunnelSlot::take(&self.tunnels) else {
                    return refuse(send, "too many tunnels").await;
                };
                #[cfg(feature = "ssh")]
                {
                    let server = {
                        let mut server = self.shared.ssh.lock().unwrap();
                        match &*server {
                            Some(loaded) => Ok(loaded.clone()),
                            None => crate::ssh::Server::load(&self.shared.data_dir)
                                .inspect(|loaded| *server = Some(loaded.clone())),
                        }
                    };
                    match server {
                        Ok(server) => server.serve(send, reader).await,
                        Err(error) => {
                            log::error!("the SSH server did not start: {error}");
                            refuse(send, "this machine could not start its SSH server").await
                        }
                    }
                }
                #[cfg(not(feature = "ssh"))]
                {
                    drop(reader);
                    refuse(send, "this machine does not serve SSH").await
                }
            }
            ClientLine::Original { target } => {
                let principal = self.principal.lock().unwrap().clone();
                let principal = match principal {
                    None => return refuse(send, "hello required").await,
                    Some(Principal::Viewer { .. }) => return refuse(send, VIEW_ONLY).await,
                    Some(Principal::Machine { .. }) => return refuse(send, MACHINE_STREAMS).await,
                    Some(principal @ (Principal::Full | Principal::Space { .. })) => principal,
                };
                crate::original::serve(
                    &self.shared.mux,
                    self.connection.remote_id().to_string(),
                    principal,
                    target,
                    self.policy,
                    send,
                )
                .await
            }
            ClientLine::Pair { .. } => refuse(send, "pairing uses tcode/pair/1").await,
            ClientLine::Machine { .. } => {
                refuse(send, "machine streams are for the machines of the group").await
            }
            ClientLine::Update { request } => self.serve_update(request, send).await,
            ClientLine::Unknown => refuse(send, UNKNOWN_LINE).await,
        }
    }

    async fn bridge(
        &self,
        send: SendStream,
        reader: LineReader,
        principal: Principal,
    ) -> io::Result<()> {
        let mut send = wire::LineWriter::new(send);
        let mut reader = wire::LineStream::new(reader);
        let full = matches!(principal, Principal::Full);
        let attachment = self.shared.mux.attach(principal, self.policy);
        let scope = self.connection.remote_id().to_string();
        let (outbound, outbound_rx) = async_channel::unbounded::<String>();
        let origin = Origin::Device {
            id: self.connection.remote_id(),
            connection: self.connection.stable_id(),
        };
        let writer = async {
            loop {
                let line = tokio::select! {
                    line = attachment.from_host.recv() => line.map_err(|_| {
                        io::Error::new(io::ErrorKind::ConnectionAborted, "host attachment closed")
                    })?,
                    line = outbound_rx.recv() => match line {
                        Ok(line) => line,
                        Err(_) => return Ok(true),
                    },
                };
                send.write_line(&line).await?;
            }
        };
        let reader = async {
            let mut _following: Option<Following> = None;
            while let Some(line) = reader.read_line(wire::MAX_LINE).await? {
                if self.connection.close_reason().is_some() {
                    break;
                }
                if line.trim().is_empty() {
                    continue;
                }
                let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&line) else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "client line is not JSON",
                    ));
                };
                if let Ok(tcode_protocol::ClientMessage { id, payload, .. }) =
                    serde_json::from_value(value.clone())
                {
                    use tcode_protocol::{ClientPayload, HostMessage, Subscription, Topic};
                    let only_full =
                        || ProtocolError::out_of_scope("hosting is available only to full devices");
                    let reply = match payload {
                        ClientPayload::Query(tcode_protocol::Query::Hosting { action }) if full => {
                            let reply = tcode_protocol::encode_line(&HostMessage::QueryResult {
                                id,
                                result: self
                                    .shared
                                    .hosting(action, origin)
                                    .map(tcode_protocol::QueryResponse::Hosting),
                            })
                            .map_err(|error| io::Error::other(error.message))?;
                            let _ = outbound.send(reply).await;
                            if !self.shared.operates(self.connection.remote_id()) {
                                outbound.close();
                                std::future::pending::<()>().await;
                            }
                            continue;
                        }
                        ClientPayload::Query(tcode_protocol::Query::Hosting { .. }) => {
                            Some(HostMessage::QueryResult {
                                id,
                                result: Err(only_full()),
                            })
                        }
                        ClientPayload::Subscribe(Subscription {
                            topic: Topic::Hosting,
                            ..
                        }) if full => {
                            let events = self.shared.hosting_listeners.subscribe();
                            let reply = tcode_protocol::encode_line(&hosting_reply(
                                id,
                                self.shared.hosting(HostingAction::State, origin),
                            ))
                            .map_err(|error| io::Error::other(error.message))?;
                            let outbound = outbound.clone();
                            _following = Some(Following(
                                tokio::spawn(async move {
                                    if outbound.send(reply).await.is_err() {
                                        return;
                                    }
                                    while let Ok(state) = events.recv().await {
                                        let Ok(line) = tcode_protocol::encode_line(&hosting_event(
                                            None, state,
                                        )) else {
                                            continue;
                                        };
                                        if outbound.send(line).await.is_err() {
                                            return;
                                        }
                                    }
                                })
                                .abort_handle(),
                            ));
                            continue;
                        }
                        ClientPayload::Subscribe(Subscription {
                            topic: Topic::Hosting,
                            ..
                        }) => Some(HostMessage::Ack {
                            id,
                            result: Err(only_full()),
                        }),
                        ClientPayload::Unsubscribe(Subscription {
                            topic: Topic::Hosting,
                            ..
                        }) => {
                            _following = None;
                            Some(HostMessage::Ack {
                                id,
                                result: Ok(tcode_protocol::CommandResponse::Unit),
                            })
                        }
                        _ => None,
                    };
                    if let Some(reply) = reply {
                        let reply = tcode_protocol::encode_line(&reply)
                            .map_err(|error| io::Error::other(error.message))?;
                        let _ = outbound.send(reply).await;
                        continue;
                    }
                }
                if let Some(key) = value.get("key").and_then(serde_json::Value::as_str) {
                    value["key"] = format!("{scope}:{key}").into();
                }
                let mut line = value.to_string();
                line.push('\n');
                attachment.to_host.send(line).await.map_err(|_| {
                    io::Error::new(io::ErrorKind::ConnectionAborted, "host attachment closed")
                })?;
            }
            Ok(false)
        };
        let result = tokio::select! {
            result = futures_lite::future::race(reader, writer) => result,
            _ = attachment.to_host.closed() => Err(io::Error::new(
                io::ErrorKind::ConnectionAborted, "host attachment closed",
            )),
        };
        attachment.to_host.close();
        send.finish();
        if let Ok(true) = result {
            send.stopped().await;
            log::info!(
                "closing {}: its access changed",
                self.connection.remote_id()
            );
            self.connection.close(5_u32.into(), b"access changed");
            return Ok(());
        }
        let result = result.map(drop);
        if result
            .as_ref()
            .is_err_and(|error| error.kind() == io::ErrorKind::InvalidData)
        {
            self.connection.close(2_u32.into(), b"protocol");
        }
        result
    }
}

const VIEW_ONLY: &str = "this machine lets the group's other devices only view it";
const MACHINE_STREAMS: &str = "a machine of the group opens only machine streams";

struct Following(tokio::task::AbortHandle);

impl Drop for Following {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(crate) fn hosting_reply(
    id: u64,
    state: Result<HostingState, ProtocolError>,
) -> tcode_protocol::HostMessage {
    match state {
        Ok(state) => hosting_event(Some(id), state),
        Err(error) => tcode_protocol::HostMessage::Ack {
            id,
            result: Err(error),
        },
    }
}

pub(crate) fn hosting_event(
    request_id: Option<u64>,
    state: HostingState,
) -> tcode_protocol::HostMessage {
    tcode_protocol::HostMessage::Event(tcode_protocol::EventEnvelope {
        request_id,
        topic: tcode_protocol::Topic::Hosting,
        event: tcode_protocol::ServerEvent::HostingReplaced(Box::new(state)),
    })
}

impl StreamTask {
    async fn serve_update(
        &self,
        request: tcode_protocol::UpdateRequest,
        mut send: SendStream,
    ) -> io::Result<()> {
        let remote = self.connection.remote_id();
        let remote_updates = self
            .shared
            .state
            .lock()
            .unwrap()
            .identity
            .roles
            .remote_updates();
        let caller = match self.shared.member_machine(&remote.to_string()) {
            Some(machine_name) => Ok(Principal::Machine {
                machine_id: remote.to_string(),
                machine_name,
            }),
            None => match self.shared.principal(remote) {
                Ok(Principal::Full) => Ok(Principal::Full),
                _ => Err(tcode_protocol::UpdateReply::NOT_ALLOWED),
            },
        }
        .and_then(|principal| {
            if remote_updates {
                Ok(principal)
            } else {
                Err(tcode_protocol::UpdateReply::OFF)
            }
        });
        let mut reply = match caller {
            Ok(principal) => machines::ask_update(&self.shared.mux, principal, request).await,
            Err(reason) => tcode_protocol::UpdateReply::refused(reason),
        };
        reply.version = Some(self.shared.version());
        wire::finish_line(&mut send, &HostLine::UpdateReply { reply }).await
    }
}

const UNKNOWN_LINE: &str = "this version does not know that kind of stream";

async fn refuse(mut send: SendStream, reason: &str) -> io::Result<()> {
    wire::finish_line(
        &mut send,
        &HostLine::Refused {
            reason: reason.into(),
        },
    )
    .await
}

fn timed_out(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, format!("{what} timed out"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use tcode_protocol::TraverseManifestState;
    use url::Url;

    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("tcode-host-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn start_test(name: &str, dir: &Path, traverse: Vec<ManifestSource>) -> TraverseHost {
        let (to_host, _host_rx) =
            async_channel::unbounded::<tcode_client::attachment::AttachmentMessage>();
        let (_host_tx, from_host) = async_channel::unbounded::<String>();
        let cfg = HostConfig {
            host_name: name.into(),
            data_dir: dir.to_owned(),
            traverse,
            pairing_enabled: true,
            bind_port: None,
        };
        TraverseHost::start(HostMux::new(to_host, from_host), cfg).expect("machine starts")
    }

    #[test]
    fn native_loopback_connections_report_lan_on_both_sides() {
        block_on(async {
            let server = Endpoint::builder(presets::Minimal)
                .relay_mode(RelayMode::Disabled)
                .clear_ip_transports()
                .bind_addr("127.0.0.1:0")
                .unwrap()
                .alpns(vec![wire::ALPN_MAIN.to_vec()])
                .bind()
                .await
                .unwrap();
            let client = Endpoint::builder(presets::Minimal)
                .relay_mode(RelayMode::Disabled)
                .clear_ip_transports()
                .bind_addr("127.0.0.1:0")
                .unwrap()
                .bind()
                .await
                .unwrap();
            let (outgoing, incoming) = tokio::time::timeout(Duration::from_secs(10), async {
                tokio::join!(client.connect(server.addr(), wire::ALPN_MAIN), async {
                    server.accept().await.unwrap().await.unwrap()
                })
            })
            .await
            .expect("the loopback connection establishes");
            let expected = PathInfo {
                direct: true,
                relay: None,
                lan: true,
                probing_direct: false,
            };
            assert_eq!(
                (path_info(&outgoing.unwrap()), path_info(&incoming)),
                (expected.clone(), expected)
            );
            client.close().await;
            server.close().await;
        });
    }

    #[test]
    fn a_self_hosted_machine_starts_without_its_manifest_and_says_why() {
        let dir = temp_dir("late-manifest");
        let manifest_path = dir.join("relays.json");
        let src_url = Url::from_file_path(&manifest_path).unwrap();
        let source = src_url.to_string();
        let host = start_test("Late", &dir, vec![ManifestSource::Custom(src_url)]);
        assert_eq!(host.shared.endpoint.address_lookup().unwrap().len(), 0);
        let [status] = <[_; 1]>::try_from(host.hosting(HostingAction::State).unwrap().traverse)
            .expect("one source");
        assert_eq!(
            (status.source, status.manifest.state),
            (source, TraverseManifestState::Failed)
        );
        assert!(
            status
                .manifest
                .error
                .as_deref()
                .is_some_and(|e| e.contains("relays.json")),
            "{:?}",
            status.manifest.error
        );
        assert!(status.relays.is_empty() && status.lookups.is_empty());
        host.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn several_sources_serve_the_union_of_their_relays_and_every_lookup() {
        let dir = temp_dir("sources");
        let manifest = |name: &str| {
            format!(
                r#"{{"version":1,"relays":[{{"url":"https://{name}.test/"}},{{"url":"https://shared.test/"}}],"pkarr":["https://{name}.test/pkarr"]}}"#
            )
        };
        let paths = ["a", "b", "late"].map(|name| dir.join(format!("{name}.json")));
        std::fs::write(&paths[0], manifest("a")).unwrap();
        std::fs::write(&paths[1], manifest("b")).unwrap();
        let sources = paths
            .iter()
            .map(|p| ManifestSource::Custom(Url::from_file_path(p).unwrap()))
            .collect();
        let host = start_test("Sources", &dir, sources);
        let mut urls: Vec<String> = host
            .shared
            .relays
            .urls::<Vec<_>>()
            .iter()
            .map(ToString::to_string)
            .collect();
        urls.sort();
        assert_eq!(
            urls,
            ["https://a.test/", "https://b.test/", "https://shared.test/"]
        );
        assert_eq!(host.shared.endpoint.address_lookup().unwrap().len(), 4);
        host.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }
}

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
    GroupInvitation, GroupMachineInfo, Hidden, HostedDevice, HostingAction, HostingState, Inbound,
    MachineRoles, OwnInterfaces, PathInfo, Principal, ProtocolError, SpaceAction, SpaceInfo,
    TraverseRelayStatus, TraverseSourceStatus,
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
    mux::{HostMux, Reach},
    runtime::block_on,
    wire::{self, ClientLine, DeviceClaim, HelloRejection, HostLine, LineReader, PairRejection},
};

mod groups;
mod invitations;
mod machines;
mod network;
mod tasks;
use groups::{GROUP_DIAL_BUDGET, connection_hints, not_in_group, remove_device};
use invitations::{HeardInvitation, IssuedInvitation, Redeems};
use machines::MachineBridge;
use network::{Network, Running, invite_traverse, settle_loop};
pub use network::{STATUS_COALESCE, StartFailure};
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
    pub open_by_default: bool,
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
    issued: Vec<IssuedInvitation>,
    heard: HashMap<String, HeardInvitation>,
    numbers: HashMap<String, u64>,
    live: HashMap<EndpointId, Vec<Connection>>,
}

struct Shared {
    this: std::sync::Weak<Shared>,
    id: String,
    mux: HostMux,
    state: Mutex<State>,
    running: Mutex<Option<Running>>,
    lifecycle: tokio::sync::Mutex<()>,
    exchanges: Arc<tokio::sync::RwLock<()>>,
    settle_wake: Arc<tokio::sync::Notify>,
    closed: AtomicBool,
    start_failure: Mutex<Option<StartFailure>>,
    traverse: Mutex<Vec<ManifestSource>>,
    bind_port: Option<u16>,
    listeners: Broadcaster<Option<Invitation>>,
    status_listeners: Broadcaster<Vec<TraverseSourceStatus>>,
    data_dir: PathBuf,
    group_wake: Arc<tokio::sync::Notify>,
    hosting_changed: Arc<tokio::sync::Notify>,
    hosting_listeners: Broadcaster<HostingState>,
    update: Mutex<tcode_protocol::UpdateWay>,
    own_interfaces: Mutex<OwnInterfaces>,
    #[cfg(feature = "ssh")]
    ssh: Mutex<Option<crate::ssh::Server>>,
    tasks: Tasks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    ThisMachine,
    Device(EndpointId),
}

pub struct TraverseHost {
    shared: Arc<Shared>,
}

impl TraverseHost {
    pub fn open(mux: HostMux, config: HostConfig) -> io::Result<TraverseHost> {
        let identity = HostIdentity::load_or_create(
            &config.data_dir,
            &config.host_name,
            config.open_by_default,
        )?;
        let shared = Arc::new_cyclic(|this| Shared {
            this: this.clone(),
            id: identity.endpoint_id().to_string(),
            mux,
            state: Mutex::new(State {
                identity,
                issued: Vec::new(),
                heard: HashMap::new(),
                numbers: HashMap::new(),
                live: HashMap::new(),
            }),
            running: Mutex::new(None),
            lifecycle: tokio::sync::Mutex::new(()),
            exchanges: Arc::new(tokio::sync::RwLock::new(())),
            settle_wake: Arc::new(tokio::sync::Notify::new()),
            closed: AtomicBool::new(false),
            start_failure: Mutex::new(None),
            traverse: Mutex::new(config.traverse),
            bind_port: config.bind_port,
            listeners: Broadcaster::new(),
            status_listeners: Broadcaster::new(),
            data_dir: config.data_dir,
            group_wake: Arc::new(tokio::sync::Notify::new()),
            hosting_changed: Arc::new(tokio::sync::Notify::new()),
            hosting_listeners: Broadcaster::new(),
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
        let weak = Arc::downgrade(&shared);
        shared
            .tasks
            .spawn(watch_hosting(weak.clone(), shared.hosting_changed.clone()));
        shared
            .tasks
            .spawn(settle_loop(weak, shared.settle_wake.clone()));
        Ok(TraverseHost { shared })
    }

    pub fn start(mux: HostMux, config: HostConfig) -> io::Result<TraverseHost> {
        let host = Self::open(mux, config)?;
        host.settle()?;
        Ok(host)
    }

    pub fn settle(&self) -> io::Result<()> {
        run_blocking(self.shared.settle())
    }

    pub fn reconfigure(&self, host_name: String, traverse: Vec<ManifestSource>) -> io::Result<()> {
        run_blocking(self.shared.reconfigure(host_name, traverse))
    }

    pub fn start_failure(&self) -> Option<StartFailure> {
        self.shared.start_failure.lock().unwrap().clone()
    }

    pub fn is_running(&self) -> bool {
        self.shared.network().is_some()
    }

    pub fn endpoint_id(&self) -> String {
        self.shared.id.clone()
    }

    pub fn wait_online(&self, timeout: Duration) {
        let Some(network) = self.shared.network() else {
            return;
        };
        block_on(async move {
            let _ = tokio::time::timeout(timeout, network.endpoint.online()).await;
        });
    }

    pub fn addr(&self) -> EndpointAddrSnapshot {
        self.shared.snapshot()
    }

    pub fn direct_addrs(&self) -> Vec<std::net::SocketAddr> {
        self.shared
            .network()
            .iter()
            .flat_map(|network| {
                let addr = network.endpoint.addr();
                addr.ip_addrs().copied().collect::<Vec<_>>()
            })
            .collect()
    }

    pub fn new_invitation(&self) -> io::Result<Invitation> {
        let _exchange = self.shared.begin()?;
        Ok(self.shared.mint(None))
    }

    pub fn invitation(&self) -> Option<Invitation> {
        let addr = self.shared.snapshot();
        self.shared.state.lock().unwrap().invitation(None, &addr)
    }

    pub fn invitation_events(&self) -> async_channel::Receiver<Option<Invitation>> {
        self.shared.listeners.subscribe()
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
        self.shared.hosting_listeners.clear();
        if let Some(link) = self.shared.mux.machine_link() {
            link.set_standing(MachineStanding {
                groups: Vec::new(),
                ..link.standing()
            });
        }
        block_on(self.shared.close());
    }
}

impl Drop for TraverseHost {
    fn drop(&mut self) {
        self.shared.abandon();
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

async fn watch_hosting(shared: std::sync::Weak<Shared>, changed: Arc<tokio::sync::Notify>) {
    let mut last: Option<HostingState> = None;
    loop {
        changed.notified().await;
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

impl Shared {
    fn traverse_status(&self) -> Vec<TraverseSourceStatus> {
        self.network()
            .map(|network| network.traverse_status())
            .unwrap_or_default()
    }

    fn invite_traverse(&self) -> Vec<String> {
        invite_traverse(&self.traverse.lock().unwrap())
    }

    fn publish_standing(&self, identity: &HostIdentity) {
        if let Some(link) = self.mux.machine_link() {
            link.set_standing(MachineStanding {
                roles: identity.roles,
                groups: identity
                    .groups
                    .iter()
                    .map(|group| GroupStanding {
                        id: group.state.id.clone(),
                        roles: identity.roles_towards(group),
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

    fn change<R>(
        &self,
        state: &mut State,
        change: impl FnOnce(&mut HostIdentity) -> io::Result<R>,
    ) -> io::Result<R> {
        let previous = state.identity.clone();
        match change(&mut state.identity) {
            Ok(out) => self.commit(state, previous).map(|()| out),
            Err(error) => {
                state.identity = previous;
                Err(error)
            }
        }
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
                link: (!state.identity.roles.invisible
                    && space.link_enabled
                    && space.link_failures < MAX_PAIRING_FAILURES)
                    .then(|| {
                        pair_url(&PairInvite {
                            host_id: addr.id.clone(),
                            secret: space.secret.clone(),
                            space: Some(space.id.clone()),
                            group: None,
                            peer: false,
                            traverse: self.invite_traverse(),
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
                    .map(|device| hosted_device(state, device, &[]))
                    .collect(),
            })
            .collect()
    }

    fn space_action(&self, action: SpaceAction) -> io::Result<Option<String>> {
        let mut state = self.state.lock().unwrap();
        let mut affected = Vec::new();
        let mut created = None;
        let mut deleted = None;
        self.change(&mut state, |identity| {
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
                        .device_mut(&device_id)
                        .ok_or_else(|| missing("device"))?;
                    device.access = DeviceGrant::Spaces(vec![space_id]);
                    device.paired = true;
                    affected.push(device_id);
                }
                SpaceAction::RemoveMember {
                    device_id,
                    regenerate_link,
                } => {
                    let device = identity
                        .device(&device_id)
                        .ok_or_else(|| missing("device"))?;
                    let DeviceGrant::Spaces(ids) = device.access.clone() else {
                        return Err(missing("member space"));
                    };
                    if regenerate_link {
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

    fn principal(&self, remote: EndpointId) -> Result<(Principal, Vec<String>), HelloRejection> {
        let state = self.state.lock().unwrap();
        let identity = &state.identity;
        let device = identity
            .device(&remote.to_string())
            .ok_or(HelloRejection::Unpaired)?;
        let access = admission(identity, device);
        if access == GroupDeviceAccess::None {
            return Err(HelloRejection::Closed);
        }
        let principal = match &device.access {
            DeviceGrant::Full if access == GroupDeviceAccess::View => Principal::Viewer {
                device_id: device.id.clone(),
                device_name: device.name.clone(),
            },
            DeviceGrant::Full => Principal::Full,
            DeviceGrant::Spaces(ids) => {
                let [id] = ids.as_slice() else {
                    return Err(HelloRejection::Unpaired);
                };
                let space = identity
                    .spaces
                    .iter()
                    .find(|space| &space.id == id)
                    .ok_or(HelloRejection::Unpaired)?;
                Principal::Space {
                    policy_revision: identity.policy_revision,
                    space_id: space.id.clone(),
                    space_name: space.name.clone(),
                    project_ids: space.project_ids.clone(),
                    device_id: device.id.clone(),
                    device_name: device.name.clone(),
                    policy: space.policy.clone(),
                }
            }
        };
        Ok((principal, device.groups.clone()))
    }

    fn revoke(&self, id: &str, origin: Origin) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        let host = state.identity.host_name.clone();
        let visible = visible_groups(&state.identity, origin);
        self.change(&mut state, |identity| {
            let Some(device) = identity.device(id) else {
                return Ok(());
            };
            let space_member = device.access != DeviceGrant::Full;
            let mut removed = false;
            for group in &mut identity.groups {
                if visible.contains(&group.state.id) && !group.state.is_direct() {
                    removed |= remove_device(&mut group.state, id, &self.id);
                }
            }
            if origin == Origin::ThisMachine || space_member {
                if let Some(device) = identity.device_mut(id) {
                    device.paired = false;
                }
            } else if !removed {
                return Err(only_here(&host));
            }
            Ok(())
        })
        .inspect_err(|error| log::error!("could not persist the revocation: {error}"))
    }

    fn hosting(
        self: &Arc<Self>,
        action: HostingAction,
        origin: Origin,
    ) -> Result<HostingState, ProtocolError> {
        if let Origin::Device(device) = origin {
            let state = self.state.lock().unwrap();
            let host = &state.identity.host_name;
            if !operates(&state.identity, &device) {
                return Err(ProtocolError::out_of_scope(format!(
                    "this device does not operate «{host}»"
                )));
            }
            if !open_to_devices(&action) {
                return Err(ProtocolError::out_of_scope(only_here(host).to_string()));
            }
        }
        let done = self.act(action, origin);
        self.settle_wake.notify_one();
        let created_space_id = done?;
        let addr = self.snapshot();
        let state = self.state.lock().unwrap();
        let identity = &state.identity;
        let visible = visible_groups(identity, origin);
        let groups: Vec<GroupInfo> = identity
            .groups
            .iter()
            .filter(|group| visible.contains(&group.state.id))
            .map(|group| self.group_info(&state, group, &addr))
            .collect();
        let invitation = match origin {
            Origin::ThisMachine => state.invitation(None, &addr),
            Origin::Device(_) => None,
        };
        Ok(HostingState {
            created_space_id,
            spaces: self.spaces(&state, &addr),
            enabled: true,
            expires_in_secs: invitation
                .as_ref()
                .map_or(0, |invitation| invitation.remaining().as_secs()),
            host_id: addr.id.clone(),
            host_name: identity.host_name.clone(),
            invite: invitation.map(|invitation| invitation.url()),
            devices: identity
                .devices
                .iter()
                .filter(|device| {
                    origin == Origin::ThisMachine
                        || device.paired
                        || device.groups.iter().any(|group| visible.contains(group))
                })
                .map(|device| hosted_device(&state, device, &visible))
                .collect(),
            traverse: self.traverse_status(),
            group: groups.iter().find(|group| !group.direct).cloned(),
            roles: Some(identity.roles),
            own_interfaces: Some(*self.own_interfaces.lock().unwrap()),
            groups,
        })
    }

    fn act(
        self: &Arc<Self>,
        action: HostingAction,
        origin: Origin,
    ) -> Result<Option<String>, ProtocolError> {
        let failed = |error: io::Error| {
            let code = match error.kind() {
                io::ErrorKind::HostUnreachable | io::ErrorKind::TimedOut => {
                    tcode_client::machines::MACHINE_UNREACHABLE
                }
                _ => "group_update_failed",
            };
            ProtocolError::new(code, error.to_string())
        };
        let begin = || self.begin().map_err(start_error);
        let (group, action) = match action {
            HostingAction::State => return Ok(None),
            HostingAction::Spaces(action) => {
                return self
                    .space_action(action)
                    .map_err(|error| ProtocolError::new("space_update_failed", error.to_string()));
            }
            HostingAction::RevokeDevice(id) => {
                return self
                    .revoke(&id, origin)
                    .map(|()| None)
                    .map_err(revoke_error);
            }
            HostingAction::SetEnabled(_) => {
                return Err(ProtocolError::new(
                    ProtocolError::UNSUPPORTED,
                    "every invitation is accepted while it lives; there is nothing to switch",
                ));
            }
            HostingAction::NewInvitation => {
                let _exchange = begin()?;
                self.mint(None);
                return Ok(None);
            }
            HostingAction::RevokeInvitation => {
                self.revoke_invitation(None).map_err(failed)?;
                return Ok(None);
            }
            HostingAction::SetAccess(roles) => {
                self.set_roles(roles).map_err(start_error)?;
                return Ok(None);
            }
            HostingAction::Link { link, address } => {
                let (network, _exchange) = begin()?;
                self.link_machine(&network, &link, address.as_deref())
                    .map_err(failed)?;
                return Ok(None);
            }
            HostingAction::InGroup { group, action } => (Some(group), action),
            HostingAction::Group(action) => (None, action),
        };
        match (group, action) {
            (None, GroupAction::Create { name }) => {
                let _exchange = begin()?;
                self.create_group(&name).map_err(failed)?;
            }
            (
                None,
                GroupAction::Join {
                    link,
                    address,
                    access,
                },
            ) => {
                let (network, _exchange) = begin()?;
                self.join_group(
                    &network,
                    &link,
                    address.as_deref(),
                    access.unwrap_or_default(),
                )
                .map_err(failed)?;
            }
            (None, action) if let Some(roles) = self.default_roles(&action) => {
                self.set_roles(roles).map_err(start_error)?;
            }
            (group, action) => {
                let id = {
                    let state = self.state.lock().unwrap();
                    let visible = visible_groups(&state.identity, origin);
                    state
                        .identity
                        .groups
                        .iter()
                        .find(|known| {
                            visible.contains(&known.state.id)
                                && match &group {
                                    Some(id) => known.state.id == *id,
                                    None => !known.state.is_direct(),
                                }
                        })
                        .map(|known| known.state.id.clone())
                        .ok_or_else(|| failed(not_in_group()))?
                };
                let _exchange = match action {
                    GroupAction::NewInvitation => Some(begin()?),
                    _ => None,
                };
                self.change_group(&id, action, origin).map_err(failed)?;
            }
        }
        Ok(None)
    }

    fn default_roles(&self, action: &GroupAction) -> Option<MachineRoles> {
        let roles = self.state.lock().unwrap().identity.roles;
        Some(match *action {
            GroupAction::SetInbound(inbound) => MachineRoles { inbound, ..roles },
            GroupAction::SetAcceptThreads(accept) => MachineRoles {
                inbound: match accept {
                    true => roles.inbound.max(Inbound::Dispatch),
                    false => Inbound::Off,
                },
                ..roles
            },
            GroupAction::SetListed(_) => roles,
            GroupAction::SetAcceptProjects(accept_projects) => MachineRoles {
                accept_projects,
                ..roles
            },
            GroupAction::SetAcceptUpdates(accept_updates) => MachineRoles {
                accept_updates,
                ..roles
            },
            GroupAction::SetViewOnly(view_only) => MachineRoles { view_only, ..roles },
            GroupAction::SetInvisible(invisible) => MachineRoles { invisible, ..roles },
            GroupAction::SetDeviceAccess(access) => MachineRoles {
                view_only: match access {
                    GroupDeviceAccess::Operate => false,
                    GroupDeviceAccess::View => true,
                    GroupDeviceAccess::None => roles.view_only,
                },
                invisible: access == GroupDeviceAccess::None,
                ..roles
            },
            _ => return None,
        })
    }

    fn set_roles(self: &Arc<Self>, roles: MachineRoles) -> io::Result<()> {
        let _exchange = if roles.invisible {
            None
        } else {
            Some(self.begin()?)
        };
        self.change(&mut self.state.lock().unwrap(), |identity| {
            identity.roles = listed(roles);
            Ok(())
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
        let remote = remote.to_string();
        let (name, platform) = device.normalized();
        let mut state = self.state.lock().unwrap();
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
            if state.identity.roles.invisible
                || !space.link_enabled
                || space.link_failures >= MAX_PAIRING_FAILURES
            {
                return reject(PairRejection::SpaceUnavailable);
            }
            if state.identity.device(&remote).is_some() {
                return reject(PairRejection::AlreadyMember);
            }
            if !constant_time_eq(space.secret.as_bytes(), secret.as_bytes()) {
                if let Err(error) = self.change(&mut state, |identity| {
                    identity.spaces[index].link_failures += 1;
                    Ok(())
                }) {
                    log::error!("could not record the space link failure: {error}");
                    return reject(PairRejection::Busy);
                }
                return reject(PairRejection::Invalid);
            }
            let space_name = space.name.clone();
            let grant = DeviceGrant::Spaces(vec![space_id.into()]);
            if let Err(error) = self.change(&mut state, |identity| {
                identity.pair(&remote, name, platform, grant);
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
        let Some(group) = self.redeem(&mut state, secret, Redeems::Any) else {
            return reject(PairRejection::Invalid);
        };
        let admitted = self.change(&mut state, |identity| {
            match group.as_deref() {
                None => identity.pair(&remote, name, platform, DeviceGrant::Full),
                Some(group) => identity
                    .group_mut(group)
                    .ok_or_else(not_in_group)?
                    .state
                    .admit_device(&remote, &name, platform.as_deref(), &self.id, None),
            }
            Ok(())
        });
        if let Err(error) = admitted {
            log::error!("could not record the paired device: {error}");
            return reject(PairRejection::Busy);
        }
        let groups: Vec<Roster> = group
            .iter()
            .filter_map(|group| state.identity.group(group))
            .map(|group| group.state.roster())
            .collect();
        HostLine::Paired {
            host_name: state.identity.host_name.clone(),
            space_name: None,
            group: groups.first().cloned(),
            groups,
        }
    }

    fn commit(&self, state: &mut State, previous: HostIdentity) -> io::Result<()> {
        let window = match local_device(&self.data_dir) {
            Ok(window) => window,
            Err(error) => {
                state.identity = previous;
                return Err(error);
            }
        };
        self.refresh_rows(&mut state.identity, window.as_ref());
        let window = window.map(|(id, _)| id.to_string());
        state.identity.apply_groups(window.as_deref());
        state.identity.policy_revision += 1;
        if let Err(error) = state.identity.save() {
            state.identity = previous;
            return Err(error);
        }
        self.publish_standing(&state.identity);
        close_changed(state, &previous);
        self.forget_invitations(state);
        let rosters = changed_rosters(&previous, &state.identity);
        if !rosters.is_empty() {
            self.write_local_hosts(&rosters);
        }
        let states = |identity: &HostIdentity| -> Vec<GroupState> {
            let groups = identity.groups.iter();
            groups.map(|group| group.state.clone()).collect()
        };
        if states(&previous) != states(&state.identity) {
            self.group_wake.notify_one();
        }
        self.hosting_changed.notify_one();
        self.settle_wake.notify_one();
        Ok(())
    }

    fn write_local_hosts(&self, rosters: &[Roster]) {
        let updated = local_device(&self.data_dir).and_then(|window| {
            if window.is_none() {
                return Ok(());
            }
            crate::hosts::update_hosts(&self.data_dir, |hosts| {
                for roster in rosters {
                    crate::hosts::apply_roster(hosts, roster, Some(&self.id));
                }
            })
        });
        if let Err(error) = updated {
            log::error!("could not save the group's machines: {error}");
        }
        crate::hosts::notify(&self.data_dir);
    }

    fn admit(&self, connection: &Connection) -> Option<Peer> {
        let remote = connection.remote_id();
        {
            let mut state = self.state.lock().unwrap();
            if state.identity.device(&remote.to_string()).is_some() {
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
        let Some(record) = state.identity.device(&id) else {
            return;
        };
        let renamed = record.name != name || record.platform != platform;
        let rebuilt = record
            .version
            .as_ref()
            .is_none_or(|known| !known.same_build(&seen));
        if renamed
            && let Err(error) = self.change(&mut state, |identity| {
                if let Some(record) = identity.device_mut(&id) {
                    record.name = name;
                    record.platform = platform;
                }
                Ok(())
            })
        {
            log::warn!("could not record the connecting device's details: {error}");
        }
        if !rebuilt {
            return;
        }
        let previous = state.identity.clone();
        if let Some(record) = state.identity.device_mut(&id) {
            record.version = Some(seen.clone());
        }
        for group in &mut state.identity.groups {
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

    fn rosters(&self, groups: &[String]) -> Vec<Roster> {
        let state = self.state.lock().unwrap();
        state
            .identity
            .groups
            .iter()
            .filter(|group| groups.contains(&group.state.id))
            .map(|group| group.state.roster())
            .collect()
    }

    fn may_update(&self, remote: EndpointId) -> Result<(Principal, Vec<String>), &'static str> {
        use tcode_protocol::UpdateReply;
        let id = remote.to_string();
        if let Some(machine_name) = self.member_machine(&id) {
            let state = self.state.lock().unwrap();
            let identity = &state.identity;
            let shared = || identity.groups_with(&id);
            if !shared().any(|group| identity.roles_towards(group).remote_updates()) {
                return Err(UpdateReply::OFF);
            }
            let groups = shared().map(|group| group.state.id.clone()).collect();
            return Ok((
                Principal::Machine {
                    machine_id: id,
                    machine_name,
                },
                groups,
            ));
        }
        let (Principal::Full, groups) = self
            .principal(remote)
            .map_err(|_| UpdateReply::NOT_ALLOWED)?
        else {
            return Err(UpdateReply::NOT_ALLOWED);
        };
        let state = self.state.lock().unwrap();
        let updates = state
            .identity
            .device(&id)
            .is_some_and(|device| state.identity.device_roles(device).remote_updates());
        if updates {
            Ok((Principal::Full, groups))
        } else {
            Err(UpdateReply::OFF)
        }
    }

    fn version(&self) -> BuildVersion {
        BuildVersion::this_build(self.update.lock().unwrap().clone())
    }

    fn host_name(&self) -> String {
        self.state.lock().unwrap().identity.host_name.clone()
    }
}

#[derive(Clone)]
pub struct HostingHandle(Arc<Shared>);

impl HostingHandle {
    pub fn hosting(&self, action: HostingAction) -> Result<HostingState, ProtocolError> {
        self.0.hosting(action, Origin::ThisMachine)
    }

    pub fn set_own_interfaces(&self, interfaces: OwnInterfaces) {
        #[cfg(feature = "native")]
        if (interfaces.window || interfaces.browser)
            && crate::native_host::ensure_window_device(&self.0.data_dir)
        {
            self.0.refresh_this_machine();
            let rosters: Vec<Roster> = {
                let state = self.0.state.lock().unwrap();
                let groups = state.identity.groups.iter();
                groups.map(|group| group.state.roster()).collect()
            };
            self.0.write_local_hosts(&rosters);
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

fn listed(roles: MachineRoles) -> MachineRoles {
    MachineRoles {
        listed: true,
        ..roles
    }
}

fn only_here(host: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("only «{host}» itself can change that"),
    )
}

pub const PORT_IN_USE: &str = "port_in_use";

fn start_error(error: io::Error) -> ProtocolError {
    let code = match error.kind() {
        io::ErrorKind::AddrInUse => PORT_IN_USE,
        _ => "start_failed",
    };
    ProtocolError::new(code, error.to_string())
}

fn open_to_devices(action: &HostingAction) -> bool {
    match action {
        HostingAction::State | HostingAction::RevokeDevice(_) | HostingAction::Spaces(_) => true,
        HostingAction::Group(action) | HostingAction::InGroup { action, .. } => matches!(
            action,
            GroupAction::RemoveMachine(_)
                | GroupAction::RemoveMachineAndDevices { .. }
                | GroupAction::RemoveDevice(_)
                | GroupAction::Admit(_)
                | GroupAction::SetLabel { .. }
                | GroupAction::SetIcon { .. }
                | GroupAction::Rename { .. }
                | GroupAction::NewInvitation
                | GroupAction::RevokeInvitation
                | GroupAction::Promote { .. }
        ),
        HostingAction::SetEnabled(_)
        | HostingAction::NewInvitation
        | HostingAction::RevokeInvitation
        | HostingAction::SetAccess(_)
        | HostingAction::Link { .. } => false,
    }
}

fn visible_groups(identity: &HostIdentity, origin: Origin) -> Vec<String> {
    match origin {
        Origin::ThisMachine => identity
            .groups
            .iter()
            .map(|group| group.state.id.clone())
            .collect(),
        Origin::Device(device) => identity
            .device(&device.to_string())
            .map(|device| device.groups.clone())
            .unwrap_or_default(),
    }
}

fn admission(identity: &HostIdentity, device: &DeviceRecord) -> GroupDeviceAccess {
    match device.access {
        DeviceGrant::Full => identity.device_roles(device).device_access(),
        DeviceGrant::Spaces(_) if identity.roles.invisible => GroupDeviceAccess::None,
        DeviceGrant::Spaces(_) => GroupDeviceAccess::Operate,
    }
}

type Membership<'a> = (&'a str, bool, Vec<(&'a str, Option<Hidden>)>);

fn memberships<'a>(identity: &'a HostIdentity, device: &DeviceRecord) -> Vec<Membership<'a>> {
    identity
        .groups
        .iter()
        .filter(|group| device.groups.contains(&group.state.id))
        .map(|group| {
            let machines = group.state.member_machines();
            (
                group.state.id.as_str(),
                group.state.is_direct(),
                machines
                    .map(|machine| (machine.id.as_str(), machine.hidden))
                    .collect(),
            )
        })
        .collect()
}

fn close_changed(state: &mut State, previous: &HostIdentity) {
    for before in &previous.devices {
        let (code, reason): (u32, &[u8]) = match state.identity.device(&before.id) {
            None => (3, b"revoked"),
            Some(now) if admission(&state.identity, now) != admission(previous, before) => {
                (5, b"access changed")
            }
            Some(now) if memberships(&state.identity, now) != memberships(previous, before) => {
                (4, b"group changed")
            }
            Some(_) => continue,
        };
        close_device(state, &before.id, code, reason);
    }
}

fn changed_rosters(previous: &HostIdentity, identity: &HostIdentity) -> Vec<Roster> {
    let shown = |group: &GroupRecord| {
        let roster = group.state.roster();
        let machines: Vec<_> = roster
            .machines
            .into_iter()
            .map(|machine| {
                (
                    machine.id,
                    machine.member,
                    machine.label,
                    machine.icon,
                    machine.hidden,
                )
            })
            .collect();
        (roster.direct, roster.title, machines)
    };
    let gone = previous
        .groups
        .iter()
        .filter(|group| identity.group(&group.state.id).is_none())
        .map(|group| {
            let mut roster = group.state.roster();
            for machine in &mut roster.machines {
                machine.member = false;
            }
            roster
        });
    identity
        .groups
        .iter()
        .filter(|group| previous.group(&group.state.id).map(shown) != Some(shown(group)))
        .map(|group| group.state.roster())
        .chain(gone)
        .collect()
}

enum Peer {
    Device,
    Machine { name: String },
}

fn run_blocking<F: std::future::Future>(future: F) -> F::Output {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(future)),
        Err(_) => block_on(future),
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

fn hosted_device(state: &State, device: &DeviceRecord, groups: &[String]) -> HostedDevice {
    let version = state
        .identity
        .groups
        .iter()
        .filter(|group| groups.contains(&group.state.id))
        .filter_map(|group| group.state.device(&device.id))
        .fold(device.version.clone(), |version, known| {
            DeviceVersion::newer(version, known.version.clone())
        });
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
    let Ok(id) = id.parse::<EndpointId>() else {
        return;
    };
    for connection in state.live.remove(&id).unwrap_or_default() {
        log::info!(
            "closing a connection of {id}: {}",
            String::from_utf8_lossy(reason)
        );
        connection.close(code.into(), reason);
    }
}

fn operates(identity: &HostIdentity, device: &EndpointId) -> bool {
    identity.device(&device.to_string()).is_some_and(|device| {
        device.access == DeviceGrant::Full
            && admission(identity, device) == GroupDeviceAccess::Operate
    })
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
            unmetered: false,
        },
        Some(TransportAddr::Relay(url)) => PathInfo {
            direct: false,
            relay: Some(url.to_string()),
            lan: false,
            probing_direct: direct_open,
            unmetered: false,
        },
        _ => PathInfo {
            direct: false,
            relay: None,
            lan: false,
            probing_direct: direct_open,
            unmetered: false,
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

#[derive(Clone)]
struct Served {
    shared: Arc<Shared>,
    network: Arc<Network>,
}

macro_rules! impl_debug_handler {
    ($($name:ident)*) => {
        $(
            #[derive(Clone)]
            struct $name(Served);
            impl std::fmt::Debug for $name {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str(stringify!($name))
                }
            }
        )*
    };
}

impl_debug_handler!(PairHandler GroupHandler MainHandler);

async fn serve_control<T: serde::de::DeserializeOwned, R: serde::Serialize>(
    shared: &Shared,
    connection: &Connection,
    label: &str,
    max: usize,
    handle: impl Fn(T) -> R,
) -> Result<(), AcceptError> {
    let Some(_exchange) = shared.exchange() else {
        return Ok(());
    };
    let accept = || async {
        tokio::time::timeout(wire::CONTROL_TIMEOUT, connection.accept_bi())
            .await
            .map_err(|_| AcceptError::from_err(timed_out(label)))
    };
    let mut accepted = accept().await??;
    loop {
        let (mut send, recv) = accepted;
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
        wire::finish_line(&mut send, &handle(line)).await?;
        match accept().await {
            Ok(Ok(next)) => accepted = next,
            Ok(Err(_)) | Err(_) => break,
        }
    }
    connection.close(0_u32.into(), b"done");
    Ok(())
}

impl ProtocolHandler for PairHandler {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let remote = connection.remote_id();
        let shared = &self.0.shared;
        serve_control(
            shared,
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
                    shared.pair(remote, &secret, &device, space.as_deref())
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
        let shared = &self.0.shared;
        serve_control(
            shared,
            &connection,
            "group stream",
            MAX_GROUP_LINE,
            |line: GroupLine| match line {
                GroupLine::Join {
                    group,
                    secret,
                    machine,
                } => shared.accept_join(&remote, &group, &secret, machine, hints.clone()),
                GroupLine::Link { secret, machine } => {
                    shared.accept_link(&remote, &secret, machine, hints.clone())
                }
                GroupLine::Sync { state, invitation } => {
                    shared.accept_sync(&remote, state, invitation, hints.clone())
                }
                GroupLine::Joined { .. } | GroupLine::Rejected { .. } => GroupLine::Rejected {
                    reason: GroupRejection::NotMember,
                },
            },
        )
        .await
    }
}

impl ProtocolHandler for MainHandler {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let Served { shared, network } = self.0.clone();
        let peer = shared.admit(&connection);
        if let Some(Peer::Machine { name }) = peer {
            let bridge = Arc::new(MachineBridge::attach(
                &shared,
                &network,
                connection.remote_id().to_string(),
                name,
            ));
            serve_streams(&shared, &network, &connection, Some(bridge)).await;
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
        serve_streams(&shared, &network, &connection, None).await;
        Ok(())
    }
}

async fn serve_streams(
    shared: &Arc<Shared>,
    network: &Network,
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
        network.tasks.spawn(async move {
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
                    group,
                } => {
                    let peer = wire::peer_version(protocol_version, version);
                    self.serve_machine(bridge, peer, group, send, reader).await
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
                let (principal, groups) = match self.shared.principal(self.connection.remote_id()) {
                    Ok(admitted) => admitted,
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
                let rosters = self.shared.rosters(&groups);
                wire::write_line(
                    &mut send,
                    &HostLine::HelloOk {
                        host_name: self.shared.host_name(),
                        protocol_version: tcode_protocol::PROTOCOL_VERSION,
                        group: rosters.iter().find(|roster| !roster.direct).cloned(),
                        groups: rosters,
                        version: Some(ours),
                    },
                )
                .await?;
                self.bridge(send, reader, principal, groups, peer.protocol_version)
                    .await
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
                crate::original::serve(&self.shared.mux, principal, target, self.policy, send).await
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
        groups: Vec<String>,
        peer_protocol: u32,
    ) -> io::Result<()> {
        let mut send = wire::LineWriter::new(send);
        let mut reader = wire::LineStream::new(reader);
        let full = matches!(principal, Principal::Full);
        let attachment = self.shared.mux.attach_within(
            principal,
            self.policy.for_peer(peer_protocol),
            Reach::Within(groups),
        );
        let scope = self.connection.remote_id().to_string();
        let (outbound, outbound_rx) = async_channel::unbounded::<String>();
        let origin = Origin::Device(self.connection.remote_id());
        let writer = async {
            loop {
                let line = tokio::select! {
                    line = attachment.from_host.recv() => line.map_err(|_| {
                        io::Error::new(io::ErrorKind::ConnectionAborted, "host attachment closed")
                    })?,
                    line = outbound_rx.recv() => match line {
                        Ok(line) => line,
                        Err(_) => return Ok(()),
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
                            let state = self.shared.hosting(HostingAction::State, origin);
                            let mut last = state.as_ref().ok().cloned();
                            let reply = tcode_protocol::encode_line(&hosting_reply(id, state))
                                .map_err(|error| io::Error::other(error.message))?;
                            let outbound = outbound.clone();
                            let shared = self.shared.clone();
                            _following = Some(Following(
                                tokio::spawn(async move {
                                    if outbound.send(reply).await.is_err() {
                                        return;
                                    }
                                    while events.recv().await.is_ok() {
                                        let Ok(state) =
                                            shared.hosting(HostingAction::State, origin)
                                        else {
                                            return;
                                        };
                                        if last
                                            .as_ref()
                                            .is_some_and(|last| same_hosting(last, &state))
                                        {
                                            continue;
                                        }
                                        last = Some(state.clone());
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
            Ok(())
        };
        let result = tokio::select! {
            result = futures_lite::future::race(reader, writer) => result,
            _ = attachment.to_host.closed() => Err(io::Error::new(
                io::ErrorKind::ConnectionAborted, "host attachment closed",
            )),
        };
        attachment.to_host.close();
        send.finish();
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
        let mut reply = match self.shared.may_update(remote) {
            Ok((principal, groups)) => {
                let reach = Reach::Within(groups);
                machines::ask_update(&self.shared.mux, principal, reach, request).await
            }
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
            open_by_default: true,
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
                unmetered: false,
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
        assert_eq!(
            host.shared
                .network()
                .unwrap()
                .endpoint
                .address_lookup()
                .unwrap()
                .len(),
            0
        );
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
            .network()
            .unwrap()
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
        assert_eq!(
            host.shared
                .network()
                .unwrap()
                .endpoint
                .address_lookup()
                .unwrap()
                .len(),
            4
        );
        host.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }
}

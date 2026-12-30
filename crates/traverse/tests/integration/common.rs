use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use tcode_client::attachment::AttachmentMessage;
use tcode_client::host::Transport;
use tcode_client::pairing::{PairInvite, PairedHost};
use tcode_client::{ConnectionFailure, ConnectionState};
use tcode_protocol::{
    GroupAction, HostingAction, HostingState, ProtocolError, SpaceAction, SpaceInfo,
};
use tcode_traverse::{DeviceIdentity, HostConfig, HostMux, PairError, TraverseHost};

pub struct TestDir(pub PathBuf);

impl TestDir {
    pub fn new(prefix: &str, tag: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "{prefix}-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        if path.exists() {
            std::fs::remove_dir_all(&path).unwrap();
        }
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub type SilentChannels = (
    async_channel::Receiver<AttachmentMessage>,
    async_channel::Sender<String>,
);

pub struct Silent {
    pub mux: HostMux,
    pub channels: SilentChannels,
}

pub fn silent_mux() -> (HostMux, SilentChannels) {
    let (to_host, host_rx) = async_channel::unbounded();
    let (host_tx, from_host) = async_channel::unbounded();
    (HostMux::new(to_host, from_host), (host_rx, host_tx))
}

pub fn silent_host() -> Silent {
    let (mux, channels) = silent_mux();
    Silent { mux, channels }
}

pub fn numeric_loopback() -> std::net::TcpListener {
    std::net::TcpListener::bind("[::1]:0").unwrap_or_else(|error| {
        assert_eq!(error.kind(), std::io::ErrorKind::AddrNotAvailable);
        std::net::TcpListener::bind("127.0.0.1:0").unwrap()
    })
}

pub fn start_host(mux: HostMux, dir: &TestDir, name: &str, bind_port: Option<u16>) -> TraverseHost {
    TraverseHost::start(
        mux,
        HostConfig {
            host_name: name.into(),
            data_dir: dir.0.clone(),
            traverse: Vec::new(),
            open_by_default: true,
            bind_port,
        },
    )
    .unwrap()
}

pub fn invite(host: &TraverseHost) -> PairInvite {
    host.new_invitation().unwrap().invite
}

pub fn group_invitation(host: &TraverseHost, group: &str) -> String {
    host.hosting(HostingAction::InGroup {
        group: group.into(),
        action: GroupAction::NewInvitation,
    })
    .unwrap()
    .groups
    .into_iter()
    .find(|known| known.id == group)
    .and_then(|known| known.invitation)
    .unwrap()
    .url
}

pub fn invite_to_group(host: &TraverseHost) -> String {
    let group = host.hosting(HostingAction::State).unwrap().group.unwrap();
    group_invitation(host, &group.id)
}

pub fn device(dir: &TestDir, name: &str) -> DeviceIdentity {
    let device = DeviceIdentity::load_or_create(&dir.0).unwrap();
    device.set_details(name.into(), None);
    device
}

pub fn offline_device(dir: &TestDir, name: &str) -> DeviceIdentity {
    let d = device(dir, name);
    d.set_lan_options(tcode_traverse::lan::LanOptions {
        browse: tcode_traverse::lan::Browse::Off,
        multicast_lock: None,
    });
    d
}

pub fn pair_local(invite: &PairInvite, device: &DeviceIdentity) -> Result<PairedHost, PairError> {
    tcode_traverse::pair_blocking(invite, Some(std::net::Ipv4Addr::LOCALHOST.into()), device)
}

pub fn next<T>(channel: &async_channel::Receiver<T>) -> Option<T> {
    channel.recv_blocking().ok()
}

pub fn wait_state(transport: &Transport, wanted: impl Fn(&ConnectionState) -> bool) {
    let mut seen = Vec::new();
    while let Some(state) = next(&transport.state) {
        if wanted(&state) {
            return;
        }
        seen.push(state);
    }
    panic!("did not observe the wanted state; saw {seen:?}");
}

pub fn wait_syncing(t: &Transport) {
    wait_state(t, |s| matches!(s, ConnectionState::Syncing { .. }));
}

pub fn wait_reconnecting(t: &Transport) {
    wait_state(t, |s| matches!(s, ConnectionState::Reconnecting { .. }));
}

pub fn wait_rejected(t: &Transport, reason: ConnectionFailure) {
    wait_state(
        t,
        |s| matches!(s, ConnectionState::Offline { reason: r } if r == &reason),
    );
}

pub fn up(state: &ConnectionState) -> bool {
    matches!(
        state,
        ConnectionState::Syncing { .. } | ConnectionState::Connected { .. }
    )
}

pub fn is_direct(state: &ConnectionState, connected: bool) -> bool {
    let path = match (connected, state) {
        (true, ConnectionState::Connected { path }) => path,
        (false, ConnectionState::Syncing { path }) => path,
        _ => return false,
    };
    matches!(
        path,
        Some(tcode_protocol::PathInfo {
            direct: true,
            relay: None,
            probing_direct: false,
            unmetered: false,
            ..
        })
    )
}

pub fn spaces(host: &TraverseHost) -> Vec<SpaceInfo> {
    host.hosting(HostingAction::State).unwrap().spaces
}

pub fn space_act(host: &TraverseHost, action: SpaceAction) -> Result<HostingState, ProtocolError> {
    host.hosting(HostingAction::Spaces(action))
}

pub fn create_space(host: &TraverseHost, name: &str) -> String {
    space_act(host, SpaceAction::Create { name: name.into() })
        .unwrap()
        .created_space_id
        .unwrap()
}

pub fn space_link_url(host: &TraverseHost, id: &str) -> Option<String> {
    spaces(host).into_iter().find(|s| s.id == id)?.link
}

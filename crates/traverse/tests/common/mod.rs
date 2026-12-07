#![allow(dead_code)]
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use tcode_client::ConnectionState;
use tcode_client::attachment::AttachmentMessage;
use tcode_client::host::Transport;
use tcode_client::pairing::{PairInvite, PairedHost};
use tcode_protocol::{HostingAction, HostingState, ProtocolError, SpaceAction, SpaceInfo};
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

pub fn silent_mux() -> (HostMux, SilentChannels) {
    let (to_host, host_rx) = async_channel::unbounded();
    let (host_tx, from_host) = async_channel::unbounded();
    (HostMux::new(to_host, from_host), (host_rx, host_tx))
}

pub fn start_host(mux: HostMux, dir: &TestDir, name: &str, bind_port: Option<u16>) -> TraverseHost {
    TraverseHost::start(
        mux,
        HostConfig {
            host_name: name.into(),
            data_dir: dir.0.clone(),
            traverse: Vec::new(),
            pairing_enabled: true,
            bind_port,
        },
    )
    .unwrap()
}

pub fn device(dir: &TestDir, name: &str) -> DeviceIdentity {
    let device = DeviceIdentity::load_or_create(&dir.0).unwrap();
    device.set_details(name.into(), None);
    device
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

pub fn up(state: &ConnectionState) -> bool {
    matches!(
        state,
        ConnectionState::Syncing { .. } | ConnectionState::Connected { .. }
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

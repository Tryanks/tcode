use std::{path::Path, sync::Arc};

use tcode_client::machines::MachineLink;
use tcode_protocol::{
    GroupAction, HostingAction, HostingState, MachineRequest, MachineResponse, ProtocolError,
};
use tcode_runtime::pipe::{HostServices, SpawnedHost, spawn_host};
use tcode_services::store::SessionStore;
use tcode_traverse::{HostMux, TraverseHost, wire};

use super::common::TestDir;

pub fn spawn(
    root: &Path,
    services: HostServices,
    seed: impl FnOnce(&SessionStore),
) -> (SpawnedHost, HostMux) {
    let store = SessionStore::open_at(root.join("store")).unwrap();
    seed(&store);
    let runtime = spawn_host(store, services).unwrap();
    let mux = HostMux::new(runtime.attachments.clone(), runtime.from_host.clone())
        .with_original_backend(Arc::new(runtime.clone()));
    (runtime, mux)
}

pub fn stop(runtime: SpawnedHost, mux: &HostMux) {
    let attachment = mux.attach(
        tcode_protocol::Principal::Full,
        tcode_client::attachment::AttachmentPolicy::LOCAL,
    );
    let link = tcode_client::HostLink::new(attachment.to_host, attachment.from_host);
    tcode_traverse::block_on(async {
        let pump = tcode_traverse::runtime().spawn({
            let link = link.clone();
            async move { link.pump().await }
        });
        link.shutdown().await.unwrap();
        runtime.to_host.close();
        runtime.stopped.recv().await.unwrap();
        link.close();
        pump.await.unwrap();
    });
}

pub struct Machine {
    pub host: Option<TraverseHost>,
    runtime: Option<tcode_runtime::pipe::SpawnedHost>,
    mux: HostMux,
    pub link: MachineLink,
}

impl Machine {
    pub fn start(dir: &TestDir, name: &str) -> Self {
        let link = MachineLink::new();
        let services = tcode_runtime::pipe::HostServices {
            machines: Some(link.clone()),
            ..Default::default()
        };
        let (runtime, mux) = spawn(&dir.0, services, |_| {});
        let mux = mux.with_machine_link(link.clone());
        let host = super::common::start_host(mux.clone(), dir, name, None);
        Self {
            host: Some(host),
            runtime: Some(runtime),
            mux,
            link,
        }
    }

    pub fn host(&self) -> &TraverseHost {
        self.host.as_ref().unwrap()
    }

    pub fn id(&self) -> String {
        self.host().endpoint_id()
    }

    pub fn addr(&self) -> iroh::EndpointAddr {
        let sock =
            std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, self.host().addr().port));
        iroh::EndpointAddr::from_parts(self.id().parse().unwrap(), [iroh::TransportAddr::Ip(sock)])
    }

    pub fn act(&self, action: HostingAction) -> HostingState {
        self.host()
            .hosting(action)
            .unwrap_or_else(|e| panic!("{e:?}"))
    }

    pub fn group(&self, action: GroupAction) -> HostingState {
        self.act(HostingAction::Group(action))
    }

    pub fn in_group(&self, group: &str, action: GroupAction) -> HostingState {
        self.act(HostingAction::InGroup {
            group: group.into(),
            action,
        })
    }

    pub fn state(&self) -> HostingState {
        self.host().hosting(HostingAction::State).unwrap()
    }

    pub fn call(
        &self,
        machine: &str,
        request: MachineRequest,
    ) -> Result<MachineResponse, ProtocolError> {
        tcode_traverse::block_on(self.link.call(machine, request, None))
    }

    pub fn stop_hosting(&mut self) {
        if let Some(host) = self.host.take() {
            host.shutdown();
        }
    }

    pub fn eventually(&self, what: &str, check: impl Fn(&HostingState) -> bool) {
        let changes = self.host().hosting_events();
        while !check(&self.state()) {
            changes
                .recv_blocking()
                .unwrap_or_else(|_| panic!("never saw {what}"));
        }
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.stop_hosting();
        if let Some(rt) = self.runtime.take() {
            stop(rt, &self.mux);
        }
    }
}

pub fn raw(key: iroh::SecretKey) -> iroh::Endpoint {
    tcode_traverse::block_on(
        iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
            .relay_mode(iroh::RelayMode::Disabled)
            .secret_key(key)
            .transport_config(wire::transport_config())
            .bind(),
    )
    .unwrap()
}

pub fn machine_key(dir: &TestDir) -> iroh::SecretKey {
    let file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.0.join("traverse.json")).unwrap()).unwrap();
    let hex = file["secret_key"].as_str().unwrap();
    let mut bytes = [0_u8; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
    }
    iroh::SecretKey::from_bytes(&bytes)
}

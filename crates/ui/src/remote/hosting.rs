use crate::ui_prelude::*;
use std::path::PathBuf;

use gpui::{BorrowAppContext as _, Global};
use tcode_client::HostLink;
use tcode_core::settings::{Settings, TraverseInstance, TraverseSetting};
use tcode_protocol::{Command, HostingAction, HostingState, SettingsPatch, TraverseSourceStatus};
use tcode_traverse::manifest::ManifestSource;
use tcode_traverse::{DeviceInfo, HostConfig, HostMux, Invitation, TraverseHost};

use crate::material::flat_labels;

pub struct RemoteController {
    mux: HostMux,
    host: Option<TraverseHost>,
    data_dir: PathBuf,
    bind_port: Option<u16>,
    local_settings_link: HostLink,
    local_settings: Settings,
    start_failure: Option<String>,
    update_way: Option<tcode_protocol::UpdateWay>,
}

impl Global for RemoteController {}

impl RemoteController {
    pub fn new(
        mux: HostMux,
        data_dir: PathBuf,
        bind_port: Option<u16>,
        local_settings_link: HostLink,
        local_settings: Settings,
    ) -> Self {
        Self {
            mux,
            host: None,
            data_dir,
            bind_port,
            local_settings_link,
            local_settings,
            start_failure: None,
            update_way: None,
        }
    }

    pub fn set_update_way(&mut self, way: tcode_protocol::UpdateWay) {
        if let Some(host) = &self.host {
            host.set_update_way(way.clone());
        }
        self.update_way = Some(way);
    }

    pub fn local_settings(&self) -> &Settings {
        &self.local_settings
    }

    pub fn machine_name(&self) -> String {
        self.local_settings
            .remote_host_name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(machine_name)
    }

    pub fn save_hosting_settings(
        &mut self,
        enabled: bool,
        traverse: TraverseSetting,
        name: Option<String>,
    ) {
        self.local_settings.remote_hosting_enabled = enabled;
        self.local_settings.traverse = traverse.clone();
        self.local_settings.remote_host_name = name.clone();
        for patch in [
            SettingsPatch::RemoteHostingEnabled(enabled),
            SettingsPatch::Traverse(traverse),
            SettingsPatch::RemoteHostName(name),
        ] {
            if let Err(error) = self
                .local_settings_link
                .dispatch(Command::PatchSettings { patch })
            {
                log::error!(
                    "could not persist local hosting settings: {}",
                    error.message
                );
            }
        }
    }

    pub fn is_hosting(&self) -> bool {
        self.host.is_some()
    }

    pub fn endpoint_id(&self) -> Option<String> {
        self.host.as_ref().map(TraverseHost::endpoint_id)
    }

    pub fn start_hosting(
        &mut self,
        traverse: &TraverseSetting,
        host_name: String,
    ) -> Result<(), String> {
        if self.host.is_some() {
            return Ok(());
        }
        let started = traverse_sources(traverse).and_then(|traverse| {
            TraverseHost::start(
                self.mux.clone(),
                HostConfig {
                    host_name,
                    data_dir: self.data_dir.clone(),
                    traverse,
                    pairing_enabled: true,
                    bind_port: self.bind_port,
                },
            )
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::AddrInUse => tr_s!("remote.host.port_in_use"),
                _ => error.to_string(),
            })
        });
        let host = match started {
            Ok(host) => host,
            Err(reason) => {
                let failure = tr_s!("remote.host.start_failed", reason = reason);
                self.start_failure = Some(failure.clone());
                return Err(failure);
            }
        };
        self.start_failure = None;
        host.set_own_interfaces(tcode_protocol::OwnInterfaces {
            window: true,
            browser: false,
        });
        if host.pairing_enabled() {
            host.new_invitation();
        }
        if let Some(way) = &self.update_way {
            host.set_update_way(way.clone());
        }
        self.host = Some(host);
        Ok(())
    }

    pub fn start_failure(&self) -> Option<&str> {
        self.start_failure.as_deref()
    }

    pub fn stop_hosting(&mut self) {
        self.start_failure = None;
        if let Some(host) = self.host.take() {
            host.shutdown();
        }
    }

    pub fn new_invitation(&mut self) {
        if let Some(host) = self.host.as_ref() {
            host.new_invitation();
        }
    }

    pub fn pairing_enabled(&self) -> bool {
        self.host
            .as_ref()
            .is_some_and(TraverseHost::pairing_enabled)
    }

    pub fn invitation(&self) -> Option<(Invitation, u64)> {
        let (invitation, remaining) = self.host.as_ref()?.invitation()?;
        (remaining.as_secs() > 0).then_some((invitation, remaining.as_secs()))
    }

    pub fn invitation_offer(&self) -> InvitationOffer {
        if !self.is_hosting() {
            return InvitationOffer::NotHosting;
        }
        if !self.pairing_enabled() {
            return InvitationOffer::PairingOff;
        }
        match self.invitation() {
            Some((invitation, remaining)) => InvitationOffer::Live {
                invitation,
                remaining,
            },
            None => InvitationOffer::Expired,
        }
    }

    pub fn traverse_status(&self) -> Vec<TraverseSourceStatus> {
        self.host
            .as_ref()
            .map(TraverseHost::traverse_status)
            .unwrap_or_default()
    }

    pub fn devices(&self) -> Vec<DeviceInfo> {
        self.host
            .as_ref()
            .map(TraverseHost::devices)
            .unwrap_or_default()
    }

    pub fn hosting(&self, action: HostingAction) -> Result<HostingState, String> {
        self.host
            .as_ref()
            .ok_or_else(|| tr_s!("spaces.not_hosting"))?
            .hosting(action)
            .map_err(|error| error.message)
    }

    pub fn traverse_events(&self) -> Option<async_channel::Receiver<Vec<TraverseSourceStatus>>> {
        self.host.as_ref().map(TraverseHost::traverse_events)
    }

    pub fn hosting_events(&self) -> Option<async_channel::Receiver<HostingState>> {
        self.host.as_ref().map(TraverseHost::hosting_events)
    }

    pub fn hosting_handle(&self) -> Option<tcode_traverse::host::HostingHandle> {
        self.host.as_ref().map(TraverseHost::hosting_handle)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum InvitationOffer {
    NotHosting,
    PairingOff,
    Expired,
    Live {
        invitation: Invitation,
        remaining: u64,
    },
}

fn traverse_sources(setting: &TraverseSetting) -> Result<Vec<ManifestSource>, String> {
    setting
        .enabled()
        .map(|instance| match instance {
            TraverseInstance::Official => Ok(ManifestSource::Official),
            TraverseInstance::Custom { url } => custom_traverse_url(url)
                .map(ManifestSource::Custom)
                .ok_or_else(|| tr_s!("remote.traverse.invalid_url")),
        })
        .collect()
}

pub(super) fn custom_traverse_url(value: &str) -> Option<url::Url> {
    let url = url::Url::parse(value.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some()).then_some(url)
}

pub fn machine_name() -> String {
    tcode_traverse::native_host::default_device_name()
}

pub(super) fn reflowing_field_row(
    id: impl Into<SharedString>,
    labels: impl IntoElement,
    field: impl FnOnce(&crate::settings_rows::FlipRow, &App) -> AnyElement,
    compact: bool,
    motion: &crate::motion::owned::Owned,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let row = crate::settings_rows::flip_row_in(motion, id, compact, window, cx);
    let field = field(&row, cx);
    let layout = kids!(
        super::access::stacking_row(compact, cx).when(!compact, |row| row.flex_wrap()),
        labels,
        row.part("field", field)
    );
    row.render(layout)
}

const FIELD_LABEL_BASIS: f32 = 200.;

pub(super) fn field_labels(
    title: SharedString,
    description: Option<SharedString>,
    compact: bool,
    cx: &App,
) -> gpui::Div {
    flat_labels(title, description, compact, cx)
        .when(!compact, |labels| labels.flex_basis(px(FIELD_LABEL_BASIS)))
}

fn switch_hosting(
    enabled: bool,
    traverse: TraverseSetting,
    name: Option<String>,
    cx: &mut App,
) -> Result<(), String> {
    let host_name = name.clone().unwrap_or_else(machine_name);
    cx.update_global::<RemoteController, _>(|controller, _| {
        if enabled {
            controller.start_hosting(&traverse, host_name)?;
        } else {
            controller.stop_hosting();
        }
        controller.save_hosting_settings(enabled, traverse, name);
        Ok(())
    })
}

pub(super) fn apply_hosting_settings(
    traverse: TraverseSetting,
    name: Option<String>,
    cx: &mut App,
) -> Result<(), String> {
    if cx
        .try_global::<RemoteController>()
        .is_some_and(RemoteController::is_hosting)
    {
        switch_hosting(false, traverse.clone(), name.clone(), cx)?;
        switch_hosting(true, traverse, name, cx)
    } else {
        cx.update_global::<RemoteController, _>(|controller, _| {
            controller.save_hosting_settings(false, traverse, name);
        });
        Ok(())
    }
}

pub(super) fn new_invitation() -> super::access::NewInvitation {
    std::rc::Rc::new(|window, cx| {
        cx.update_global::<RemoteController, _>(|controller, _| controller.new_invitation());
        window.refresh();
    })
}

use std::{future::Future, io, pin::Pin};

use futures_lite::{AsyncRead, AsyncWrite};
use serde::{Deserialize, Serialize};

use crate::{
    ConnectionState,
    pairing::{PairInvite, PairedHost},
};

pub type HostFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

pub struct Transport {
    pub originals: Option<std::sync::Arc<dyn crate::original::OriginalOpener>>,
    pub to_host: crate::outgoing::Outgoing,
    pub from_host: async_channel::Receiver<String>,
    pub state: async_channel::Receiver<ConnectionState>,
    pub current_host: Option<LiveHost>,
}

#[derive(Clone)]
pub struct LiveHost {
    host: std::sync::Arc<std::sync::Mutex<PairedHost>>,
    tunnels: Option<std::sync::Arc<dyn TunnelOpener>>,
}

impl LiveHost {
    pub fn new(host: PairedHost) -> Self {
        Self {
            host: std::sync::Arc::new(std::sync::Mutex::new(host)),
            tunnels: None,
        }
    }

    pub fn with_tunnels(host: PairedHost, tunnels: std::sync::Arc<dyn TunnelOpener>) -> Self {
        Self {
            tunnels: Some(tunnels),
            ..Self::new(host)
        }
    }

    pub fn snapshot(&self) -> PairedHost {
        self.host.lock().unwrap().clone()
    }

    pub fn authenticated(&self, host: &PairedHost) {
        *self.host.lock().unwrap() = host.clone();
    }

    pub fn tunnels(&self) -> Option<std::sync::Arc<dyn TunnelOpener>> {
        self.tunnels.clone()
    }
}

pub struct Tunnel {
    pub read: Box<dyn AsyncRead + Send + Unpin>,
    pub write: Box<dyn AsyncWrite + Send + Unpin>,
}

impl std::fmt::Debug for Tunnel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Tunnel")
    }
}

pub type TunnelFuture = Pin<Box<dyn Future<Output = io::Result<Tunnel>> + Send>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamTarget {
    Tcp { host: String, port: u16 },
    Ssh,
}

pub trait TunnelOpener: Send + Sync {
    fn open(&self, target: StreamTarget) -> TunnelFuture;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceIdentity {
    pub id: String,
    pub name: String,
    pub platform: Option<String>,
}

pub const MAX_DEVICE_ID_LEN: usize = 64;

pub fn valid_device_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_DEVICE_ID_LEN && !id.chars().any(char::is_control)
}

pub fn persistent_device_id(stored: Option<String>, store: impl FnOnce(&str)) -> String {
    if let Some(id) = stored.filter(|id| valid_device_id(id)) {
        return id;
    }
    let id = uuid::Uuid::new_v4().to_string();
    store(&id);
    id
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFailure {
    pub file: String,
    pub error: String,
}

impl FileFailure {
    pub fn new(file: impl Into<String>, error: impl std::fmt::Display) -> Self {
        Self {
            file: file.into(),
            error: error.to_string(),
        }
    }
}

impl std::fmt::Display for FileFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.file, self.error)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientPreferences {
    pub appearance: Option<tcode_core::settings::ThemeMode>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opaque_background: bool,
    pub language: Option<String>,
    pub device_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub navigation: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_attachment_limit_mib: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_panel_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_collapsed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_size: Option<(u32, u32)>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub window_maximized: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub system_notifications: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tray: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub start_in_tray: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub model_dictation: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_recordings: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub five_hour_usage_spent_before_reset_hours: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly_usage_spent_before_reset_hours: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub usage_shows_remaining: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_layout: Option<tcode_core::settings::SidebarLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspacePreference>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkspaceScope {
    Empty,
    Local,
    Host { host_id: String },
    Group { group_id: String },
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalGroup {
    pub id: String,
    pub name: String,
    pub direct: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspacePreference {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<WorkspaceScope>,
    #[serde(default)]
    pub hosts: Vec<WorkspaceHost>,
    #[serde(default, alias = "left", skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceHost {
    pub host_id: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedFile {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub enum PickedEntry {
    Bytes(PickedFile),
    OpenFile {
        name: String,
        file: std::fs::File,
        size: u64,
    },
    Directory {
        name: String,
    },
    TooLarge {
        name: String,
    },
    Unreadable {
        name: String,
        error: DeviceFailure,
    },
}

#[derive(Debug)]
pub struct DroppedFiles {
    pub position: Option<(f32, f32)>,
    pub entries: Vec<PickedEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceFailure {
    Unsupported,
    NoCamera,
    CameraDenied,
    Busy,
    CannotOpen,
    Unreadable,
    PhotosDenied,
    Platform(String),
}

impl DeviceFailure {
    pub fn from_native(report: String) -> Self {
        match report.as_str() {
            "no_camera" => Self::NoCamera,
            "camera_denied" => Self::CameraDenied,
            "busy" => Self::Busy,
            "cannot_open" => Self::CannotOpen,
            "unreadable" => Self::Unreadable,
            "photos_denied" => Self::PhotosDenied,
            _ => Self::Platform(report),
        }
    }
}

pub trait AppUpdate {
    fn status(&self) -> tcode_protocol::TcodeUpdateStatus;
    fn changes(&self) -> async_channel::Receiver<()>;
    fn check(&self) {}
    fn download(&self) {}
    fn install(&self) {}
}

pub trait LaunchAtLogin: Send + Sync {
    fn enabled(&self) -> bool;
    fn set_enabled(&self, enabled: bool) -> Result<(), String>;
}

pub trait ClientHost: 'static {
    fn launch_at_login(&self) -> Option<std::sync::Arc<dyn LaunchAtLogin>> {
        None
    }

    fn app_update(&self) -> Option<std::rc::Rc<dyn AppUpdate>> {
        None
    }

    fn speech_recognizer(&self) -> Option<std::rc::Rc<dyn crate::speech::SpeechRecognizer>> {
        None
    }

    fn model_speech(&self, _link: &crate::HostLink) -> Option<crate::speech::ModelSpeech> {
        None
    }

    fn voice_recorder(&self) -> Option<std::rc::Rc<dyn crate::speech::VoiceRecorder>> {
        None
    }

    fn word_segmenter(&self) -> Option<std::rc::Rc<dyn crate::words::WordSegmenter>> {
        crate::words::system()
    }

    fn device_name(&self) -> String;

    fn device_id(&self) -> Result<String, FileFailure>;

    fn device_platform(&self) -> Option<String>;

    fn load_preferences(&self) -> Result<ClientPreferences, FileFailure> {
        Ok(ClientPreferences::default())
    }

    fn save_preferences(&self, _preferences: &ClientPreferences) -> Result<(), FileFailure> {
        Ok(())
    }

    fn outbox_storage(&self, _host_id: &str) -> Option<std::sync::Arc<dyn crate::outbox::Storage>> {
        None
    }

    fn load_hosts(&self) -> Result<Vec<PairedHost>, FileFailure>;
    fn save_hosts(&self, hosts: &[PairedHost]) -> Result<(), FileFailure>;

    fn saved_hosts_changes(&self) -> Option<async_channel::Receiver<()>> {
        None
    }

    fn remember_host(&self, host: PairedHost) -> Result<(), FileFailure> {
        let mut hosts = self.load_hosts()?;
        crate::pairing::remember_host(&mut hosts, host);
        self.save_hosts(&hosts)
    }

    fn remove_host(&self, host_id: &str) -> Result<(), FileFailure> {
        let mut hosts = self.load_hosts()?;
        hosts.retain(|host| host.host_id != host_id);
        self.save_hosts(&hosts)
    }

    fn stamp_connected(&self, host_id: &str, timestamp: u64) {
        let stamped = self.load_hosts().and_then(|mut hosts| {
            match hosts.iter_mut().find(|host| host.host_id == host_id) {
                Some(host) => {
                    host.last_connected_unix = Some(timestamp);
                    self.save_hosts(&hosts)
                }
                None => Ok(()),
            }
        });
        if let Err(error) = stamped {
            log::error!("could not record machine connection: {error}");
        }
    }

    fn local_machine_id(&self) -> Result<Option<String>, FileFailure> {
        Ok(None)
    }

    fn local_machine_groups(&self) -> Result<Vec<LocalGroup>, FileFailure> {
        Ok(Vec::new())
    }

    fn last_host_id(&self) -> Option<String>;
    fn set_last_host_id(&self, host_id: Option<&str>);

    fn fixed_machine(&self) -> bool {
        false
    }

    fn pair(
        &self,
        invite: PairInvite,
        address: Option<std::net::IpAddr>,
    ) -> HostFuture<'_, Result<PairedHost, crate::pairing::PairError>> {
        let _ = (invite, address);
        Box::pin(async { Err(crate::pairing::PairError::Unsupported) })
    }

    fn connect(&self, host: &PairedHost) -> Transport;

    fn request_update(
        &self,
        _host: &PairedHost,
        _request: tcode_protocol::UpdateRequest,
    ) -> HostFuture<'static, Result<tcode_protocol::UpdateReply, crate::ConnectionFailure>> {
        Box::pin(async {
            Ok(tcode_protocol::UpdateReply::refused(
                tcode_protocol::UpdateReply::UNAVAILABLE,
            ))
        })
    }

    fn supports_qr(&self) -> bool {
        false
    }

    fn scan_qr(&self) -> HostFuture<'_, Result<Option<String>, DeviceFailure>> {
        Box::pin(async { Err(DeviceFailure::Unsupported) })
    }

    fn supports_media_picker(&self) -> bool {
        false
    }

    fn pick_media(&self) -> HostFuture<'_, Result<Vec<PickedEntry>, DeviceFailure>> {
        Box::pin(async { Err(DeviceFailure::Unsupported) })
    }

    fn supports_file_picker(&self) -> bool {
        false
    }

    fn pick_files(&self) -> HostFuture<'_, Result<Vec<PickedEntry>, DeviceFailure>> {
        Box::pin(async { Err(DeviceFailure::Unsupported) })
    }

    fn dropped_files(&self) -> Option<async_channel::Receiver<DroppedFiles>> {
        None
    }

    fn supports_artifact_delivery(&self) -> bool {
        false
    }

    fn deliver_artifact(&self, _name: &str, _mime: &str, _bytes: &[u8]) -> Result<(), String> {
        Err("this client cannot save files".into())
    }

    fn file_saver(&self) -> Option<std::rc::Rc<dyn FileSaver>> {
        None
    }

    fn supports_image_saving(&self) -> bool {
        false
    }

    fn save_image(
        &self,
        _name: &str,
        _mime: &str,
        _bytes: &[u8],
    ) -> HostFuture<'static, Result<(), DeviceFailure>> {
        Box::pin(async { Err(DeviceFailure::Unsupported) })
    }

    fn open_in_editor(&self, _path: &std::path::Path) -> Option<Result<(), String>> {
        None
    }

    fn machine_editor(&self) -> Option<std::rc::Rc<dyn MachineEditor>> {
        None
    }
}

pub trait FileSaver {
    fn scratch(&self) -> std::path::PathBuf;

    fn save(&self, file: &std::path::Path) -> HostFuture<'static, Result<bool, DeviceFailure>>;
}

pub trait MachineEditor {
    fn settings_file(&self) -> Option<std::path::PathBuf>;

    fn open(&self, target: MachinePath) -> HostFuture<'static, Result<(), String>>;
}

#[derive(Clone)]
pub struct MachinePath {
    pub host_id: String,
    pub path: String,
    pub tunnels: std::sync::Arc<dyn TunnelOpener>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_id_is_reused_when_valid_and_minted_and_stored_otherwise() {
        let stored = std::cell::Cell::new(None);
        let keep = "3f2b8c6e-1d4a-4b9e-8c7d-2a1f0e9d8c7b".to_owned();
        assert_eq!(
            persistent_device_id(Some(keep.clone()), |id| stored.set(Some(id.to_owned()))),
            keep
        );
        assert_eq!(stored.take(), None, "a usable id must not be rewritten");
        for damaged in [
            None,
            Some(String::new()),
            Some("a\u{0}b".into()),
            Some("x".repeat(65)),
        ] {
            let minted = persistent_device_id(damaged, |id| stored.set(Some(id.to_owned())));
            assert!(valid_device_id(&minted));
            assert_eq!(stored.take().as_deref(), Some(minted.as_str()));
        }
    }
}

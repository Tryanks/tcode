//! Platform services shared by every tcode client.
//!
//! This contract deliberately contains no UI-runtime types. Adapters await the
//! returned local futures and marshal their results onto their own UI thread.

use std::{future::Future, io, pin::Pin};

use futures_lite::{AsyncRead, AsyncWrite};
use serde::{Deserialize, Serialize};

use crate::{
    ConnectionState,
    pairing::{PairInvite, PairedHost},
};

/// A future which may remain on the thread that created it.
pub type HostFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// A live link to a host: NDJSON lines in both directions plus connection state.
pub struct Transport {
    pub originals: Option<std::sync::Arc<dyn crate::original::OriginalOpener>>,
    pub to_host: crate::outgoing::Outgoing,
    pub from_host: async_channel::Receiver<String>,
    pub state: async_channel::Receiver<ConnectionState>,
    /// Native routes follow this attachment's authenticated endpoint even when
    /// persisting it fails. Local and fixed-origin browser transports use None.
    pub current_host: Option<LiveHost>,
}

/// The transport publishes its current pairing before emitting Syncing.
/// Consumers take an atomic snapshot; saved hosts are only restart storage. A
/// transport that can carry raw tunnels to the machine attaches its
/// [`TunnelOpener`] here, so Preview reaches the machine over the same
/// authenticated link as the protocol.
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

    /// Called by the owning transport only after authenticating the endpoint.
    pub fn authenticated(&self, host: &PairedHost) {
        *self.host.lock().unwrap() = host.clone();
    }

    pub fn tunnels(&self) -> Option<std::sync::Arc<dyn TunnelOpener>> {
        self.tunnels.clone()
    }
}

/// One raw byte tunnel to a [`StreamTarget`] on the paired machine. Closing
/// the write half tells the machine to shut down its write side to the
/// target; end of stream on the read half means the target closed its side.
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

/// What a tunnel reaches on the paired machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamTarget {
    /// A TCP service, dialled from the machine as any local program would.
    Tcp { host: String, port: u16 },
    /// The machine's own SSH server, for an editor's remote development.
    Ssh,
}

/// Opens tunnels to a [`StreamTarget`] on the paired machine, over the
/// attachment's current connection. Fails at once while the attachment is
/// reconnecting; tunnels opened on an earlier connection end with it.
pub trait TunnelOpener: Send + Sync {
    fn open(&self, target: StreamTarget) -> TunnelFuture;
}

/// What a client says about itself when pairing and connecting; the host
/// keeps one device record per `id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceIdentity {
    pub id: String,
    pub name: String,
    /// Operating system name and version, such as `Android 15` or `macOS 26.0`.
    pub platform: Option<String>,
}

/// Hosts accept a device id of at most this many bytes; longer or
/// control-bearing values are treated as absent.
pub const MAX_DEVICE_ID_LEN: usize = 64;

/// Whether a stored or received device id is one a host will accept.
pub fn valid_device_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_DEVICE_ID_LEN && !id.chars().any(char::is_control)
}

/// The client's persistent device id: the stored value when it is usable,
/// otherwise a freshly minted UUID that `store` persists for the next read.
pub fn persistent_device_id(stored: Option<String>, store: impl FnOnce(&str)) -> String {
    if let Some(id) = stored.filter(|id| valid_device_id(id)) {
        return id;
    }
    let id = uuid::Uuid::new_v4().to_string();
    store(&id);
    id
}

/// A file of this client's own that exists and could not be used: what it
/// holds is not used, and nothing is written over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFailure {
    /// The file as the user finds it: a file of the data directory, such as
    /// `hosts.json`, or a browser's site-data key.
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

/// Preferences which belong to the client and are never sent to the host.
/// A record holding a value this build does not know cannot be read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientPreferences {
    pub appearance: Option<tcode_core::settings::ThemeMode>,
    /// A language code, or `"system"` for the system's.
    pub language: Option<String>,
    pub device_name: Option<String>,
    /// Opaque, client-local UI restoration state. The shell owns its schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub navigation: Option<serde_json::Value>,
    /// Per-image ceiling, in MiB, this device applies to attachments it sends
    /// across the internet; `None` is
    /// [`tcode_core::attachments::DEFAULT_REMOTE_BYTES`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_attachment_limit_mib: Option<u32>,
    /// The width, in points, the user dragged a right panel to. One value:
    /// every conversation's panel in every pane rests at it, as far as its
    /// pane allows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_panel_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_collapsed: Option<bool>,
    /// The width and height, in points, the desktop window last closed at,
    /// or would have returned to had it closed maximized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_size: Option<(u32, u32)>,
    /// Whether the desktop window last closed maximized.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub window_maximized: bool,
    /// Whether a thread that starts waiting on an approval while no Tcode
    /// window is active also posts a system notification.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub system_notifications: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_layout: Option<tcode_core::settings::SidebarLayout>,
    /// `None` until this device first arranges its workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspacePreference>,
}

/// Which view the window is open on: no host, this machine alone, one saved
/// machine (standalone, a group member viewed alone, or a space), or one
/// machine group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkspaceScope {
    Empty,
    Local,
    Host { host_id: String },
    Group { group_id: String },
}

/// Which view this device's window shows, plus the order, fold state and
/// hidden members kept for machine-group views.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspacePreference {
    /// What this device's window currently shows. `None` on a preference
    /// written before scopes existed; derived once on launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<WorkspaceScope>,
    /// Preferred order and fold state of hosts in a group view.
    #[serde(default)]
    pub hosts: Vec<WorkspaceHost>,
    /// Group members this device hid from their group's view.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceHost {
    /// A saved host's id, or `"local"` for the host in this process.
    pub host_id: String,
    /// Whether the window folds this host's section away.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
}

/// One file a platform picker handed back, already read into memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedFile {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// One entry dropped onto a client whose platform exposes file contents rather
/// than filesystem paths (the browser).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DroppedEntry {
    File(PickedFile),
    /// A folder the user dropped; remote clients cannot send folders whole.
    Directory {
        name: String,
    },
    /// A file larger than [`tcode_core::attachments::MAX_UPLOAD_BYTES`], rejected
    /// before reading its bytes into client memory.
    TooLarge {
        name: String,
    },
    /// A dropped file whose contents could not be read.
    Unreadable {
        name: String,
        error: String,
    },
}

/// Files dropped onto the window from outside, at window-relative logical
/// pixels (`position`) when the drop surface knows where they landed.
#[derive(Debug, Clone, PartialEq)]
pub struct DroppedFiles {
    pub position: Option<(f32, f32)>,
    pub entries: Vec<DroppedEntry>,
}

/// Why the platform's camera scan or picker gave nothing back. The client
/// shows it in the user's language; only [`Self::Platform`] carries words,
/// the platform's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceFailure {
    /// This client has no such camera or picker.
    Unsupported,
    /// The device has no camera.
    NoCamera,
    /// The user has not allowed the camera.
    CameraDenied,
    /// Another scan or pick is still open.
    Busy,
    /// The platform could not show its scanner or picker.
    CannotOpen,
    /// An item the user chose could not be read.
    Unreadable,
    Platform(String),
}

impl DeviceFailure {
    /// A failure as a native layer reports it: the code it sends for a
    /// failure it names (`no_camera`, `camera_denied`, `busy`, `cannot_open`,
    /// `unreadable`), else the platform's text.
    pub fn from_native(report: String) -> Self {
        match report.as_str() {
            "no_camera" => Self::NoCamera,
            "camera_denied" => Self::CameraDenied,
            "busy" => Self::Busy,
            "cannot_open" => Self::CannotOpen,
            "unreadable" => Self::Unreadable,
            _ => Self::Platform(report),
        }
    }
}

/// Persistence, pairing, transport, and platform facilities for a tcode client.
pub trait ClientHost: 'static {
    /// Native dictation supplied by this client platform, when available.
    fn speech_recognizer(&self) -> Option<std::rc::Rc<dyn crate::speech::SpeechRecognizer>> {
        None
    }

    /// The platform's word segmentation, for a double-clicked word.
    fn word_segmenter(&self) -> Option<std::rc::Rc<dyn crate::words::WordSegmenter>> {
        crate::words::system()
    }

    /// Name this device presents to hosts while pairing and connecting.
    fn device_name(&self) -> String;

    /// Stable, client-generated id (see [`persistent_device_id`]) so a host
    /// keeps one record for this device however often it pairs again; the
    /// file that holds it, when it exists and cannot be read.
    fn device_id(&self) -> Result<String, FileFailure>;

    /// Operating system name and version shown next to the device name on hosts.
    fn device_platform(&self) -> Option<String>;

    /// What this client saved; nothing saved is the defaults.
    fn load_preferences(&self) -> Result<ClientPreferences, FileFailure> {
        Ok(ClientPreferences::default())
    }

    /// Refused, with why, while the saved preferences cannot be read.
    fn save_preferences(&self, _preferences: &ClientPreferences) -> Result<(), FileFailure> {
        Ok(())
    }

    fn outbox_storage(&self, _host_id: &str) -> Option<std::sync::Arc<dyn crate::outbox::Storage>> {
        None
    }

    /// The saved machines; nothing saved is none.
    fn load_hosts(&self) -> Result<Vec<PairedHost>, FileFailure>;
    fn save_hosts(&self, hosts: &[PairedHost]) -> Result<(), FileFailure>;

    /// Wakes after the saved machines change, for as long as it is held:
    /// a group's roster arrives with a pairing, a connection or the machine
    /// in this process joining the group, none of which the window asked
    /// for. `None` where nothing else changes them.
    fn saved_hosts_changes(&self) -> Option<async_channel::Receiver<()>> {
        None
    }

    /// Replace one pairing while preserving unrelated saved machines. Native
    /// adapters make these mutations atomic with transport address updates.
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

    /// Bookkeeping no one waits on, so a failure is only logged.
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

    /// The id of the machine hosted from this client's own data, which is
    /// never also one of its remote machines.
    fn local_machine_id(&self) -> Result<Option<String>, FileFailure> {
        Ok(None)
    }

    /// The machine group `(id, name)` that the host sharing this client's data
    /// belongs to, if any.
    fn local_machine_group(&self) -> Result<Option<(String, String)>, FileFailure> {
        Ok(None)
    }

    /// `Some(id)` of the host to reconnect to on launch.
    fn last_host_id(&self) -> Option<String>;
    fn set_last_host_id(&self, host_id: Option<&str>);

    /// A browser is signed in with the machine that served it and can reach
    /// no other: the shell offers it no way to add or re-pair a machine, and
    /// [`ClientHost::pair`] is never called on it.
    fn fixed_machine(&self) -> bool {
        false
    }

    /// Exchange the invitation's secret for a pairing with exactly the
    /// machine the invitation names. `address` is the machine's IP address
    /// as the user typed it after an attempt found no path to the machine;
    /// it is dialed at the invitation's port.
    fn pair(
        &self,
        invite: PairInvite,
        address: Option<std::net::IpAddr>,
    ) -> HostFuture<'_, Result<PairedHost, crate::pairing::PairError>> {
        let _ = (invite, address);
        Box::pin(async { Err(crate::pairing::PairError::Unsupported) })
    }

    /// Open a reconnecting link. Dropping the returned channels ends it.
    fn connect(&self, host: &PairedHost) -> Transport;

    fn supports_qr(&self) -> bool {
        false
    }

    /// Read one QR code with the camera. Closing the scanner resolves to
    /// `None`.
    fn scan_qr(&self) -> HostFuture<'_, Result<Option<String>, DeviceFailure>> {
        Box::pin(async { Err(DeviceFailure::Unsupported) })
    }

    /// Whether [`pick_images`](Self::pick_images) opens the platform's own
    /// media picker. Desktops attach by paste and drop instead.
    fn supports_image_picker(&self) -> bool {
        false
    }

    /// Let the user choose images in the platform's media picker, as many as
    /// the picker itself allows. Dismissing the picker resolves to an empty
    /// list; `Err` is a real failure to show.
    fn pick_images(&self) -> HostFuture<'_, Result<Vec<PickedFile>, DeviceFailure>> {
        Box::pin(async { Err(DeviceFailure::Unsupported) })
    }

    /// Whether [`pick_files`](Self::pick_files) opens a platform file picker.
    /// Desktops attach by drop and paste instead.
    fn supports_file_picker(&self) -> bool {
        false
    }

    /// Let the user choose files of any type. Dismissing the picker resolves
    /// to an empty list; `Err` is a real failure to show.
    fn pick_files(&self) -> HostFuture<'_, Result<Vec<PickedFile>, DeviceFailure>> {
        Box::pin(async { Err(DeviceFailure::Unsupported) })
    }

    /// Receives files dropped onto the window on platforms whose GPUI backend
    /// cannot deliver filesystem paths (`ExternalPaths`), such as the browser.
    /// `None` where GPUI delivers `FileDropEvent` directly.
    fn dropped_files(&self) -> Option<async_channel::Receiver<DroppedFiles>> {
        None
    }

    /// Whether [`ClientHost::deliver_artifact`] can actually hand a produced
    /// file to the user here (a browser download, a share sheet). Views ask
    /// before offering the action, so a client without one shows Copy instead of
    /// a button that silently does nothing.
    fn supports_artifact_delivery(&self) -> bool {
        false
    }

    /// Hand finished bytes to the platform's own delivery path. `Err` is a real
    /// failure worth reporting; callers must check
    /// [`ClientHost::supports_artifact_delivery`] first.
    fn deliver_artifact(&self, _name: &str, _mime: &str, _bytes: &[u8]) -> Result<(), String> {
        Err("this client cannot save files".into())
    }

    /// Open a path in the user's external editor. `None` means this client has
    /// no editor integration; the path is always one this client can reach.
    fn open_in_editor(&self, _path: &std::path::Path) -> Option<Result<(), String>> {
        None
    }

    /// The editor that opens paired machines' directories over this
    /// client's connections to them; `None` where the client has none.
    fn machine_editor(&self) -> Option<std::rc::Rc<dyn MachineEditor>> {
        None
    }
}

/// An editor whose own remote development reaches a paired machine through
/// this client's connection to it.
pub trait MachineEditor {
    /// The editor settings file Tcode adds an entry per machine to.
    fn settings_file(&self) -> Option<std::path::PathBuf>;

    /// Open `target`, resolving once the editor was asked to or with why it
    /// could not be. Called only once the user agreed to what this does,
    /// Tcode's entries in [`Self::settings_file`] included.
    fn open(&self, target: MachinePath) -> HostFuture<'static, Result<(), String>>;
}

/// A directory on a paired machine, as [`MachineEditor::open`] opens it.
#[derive(Clone)]
pub struct MachinePath {
    pub host_id: String,
    /// Absolute, as the machine writes it.
    pub path: String,
    /// The attachment's tunnels, which the editor's connection travels.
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

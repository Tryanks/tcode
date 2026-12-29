use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use iroh::{EndpointId, SecretKey};
use serde::{Deserialize, Serialize};
use tcode_protocol::{GroupDeviceAccess, Inbound, MachineRoles};

use crate::group::{DeviceVersion, GroupRecord, LeftGroup, MachineAccepts};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRecord {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    pub created_unix: u64,
    pub access: DeviceGrant,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<DeviceVersion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum DeviceGrant {
    Full,
    Spaces(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceRecord {
    pub id: String,
    pub name: String,
    pub created_unix: u64,
    pub project_ids: Vec<String>,
    pub secret: String,
    pub link_enabled: bool,
    pub link_failures: u8,
    #[serde(default = "tcode_protocol::SpacePolicy::unrestricted")]
    pub policy: tcode_protocol::SpacePolicy,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden_from_threads: bool,
}

#[derive(Debug, Clone)]
pub struct HostIdentity {
    pub host_name: String,
    secret_key: SecretKey,
    pub devices: Vec<DeviceRecord>,
    pub spaces: Vec<SpaceRecord>,
    pub policy_revision: u64,
    pub pairing_enabled: bool,
    pub group: Option<GroupRecord>,
    pub roles: MachineRoles,
    pub left: Vec<LeftGroup>,
    path: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct HostFile {
    v: u32,
    host_name: String,
    secret_key: String,
    devices: Vec<DeviceRecord>,
    spaces: Vec<SpaceRecord>,
    policy_revision: u64,
    pairing_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group: Option<GroupRecord>,
    roles: MachineRoles,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    left: Vec<LeftGroup>,
}

#[derive(Deserialize)]
struct OlderHostFile {
    host_name: String,
    secret_key: String,
    #[serde(default)]
    devices: Vec<DeviceRecord>,
    #[serde(default)]
    spaces: Vec<SpaceRecord>,
    #[serde(default)]
    policy_revision: u64,
    #[serde(default = "enabled")]
    pairing_enabled: bool,
    #[serde(default)]
    group: Option<GroupRecord>,
    #[serde(default = "enabled")]
    accept_threads: bool,
    #[serde(default)]
    accept_projects: bool,
    #[serde(default = "enabled")]
    accept_updates: bool,
    #[serde(default)]
    device_access: GroupDeviceAccess,
}

const VERSION: u32 = 7;
const OLDER_VERSIONS: [u64; 4] = [3, 4, 5, 6];

fn enabled() -> bool {
    true
}

pub const HOST_FILE: &str = "traverse.json";

fn control_enabled(data_dir: &Path) -> bool {
    match read_json_if_present::<serde_json::Value>(&data_dir.join("settings.json")) {
        Ok(settings) => settings
            .and_then(|settings| settings["control"]["enabled"].as_bool())
            .unwrap_or(true),
        Err(error) => {
            log::warn!("reading settings.json while upgrading {HOST_FILE}: {error}");
            false
        }
    }
}

fn older_roles(file: &OlderHostFile, control: bool) -> MachineRoles {
    let threads = if file.accept_threads && control {
        Inbound::All
    } else {
        Inbound::Off
    };
    let in_group = file.group.is_some();
    let base = MachineRoles {
        inbound: Inbound::Off,
        listed: true,
        accept_projects: false,
        view_only: false,
        accept_updates: file.accept_updates,
        invisible: false,
    };
    match (file.device_access, in_group) {
        (GroupDeviceAccess::Operate, _) => MachineRoles {
            inbound: threads,
            accept_projects: file.accept_projects,
            ..base
        },
        (GroupDeviceAccess::View, true) => MachineRoles {
            view_only: true,
            ..base
        },
        (GroupDeviceAccess::None, true) => MachineRoles {
            invisible: true,
            ..base
        },
        (_, false) => base,
    }
}

fn upgrade_group(group: &mut GroupRecord, devices: &[DeviceRecord]) {
    group.state.upgrade();
    let members = &group.state.devices;
    group.declined.retain(|declined| {
        members.iter().any(|device| {
            device.id == declined.id
                && device.entry.counter == declined.counter
                && device.is_member()
        }) && !devices.iter().any(|record| record.id == declined.id)
    });
}

impl HostIdentity {
    pub fn load_or_create(data_dir: &Path, host_name: &str) -> io::Result<Self> {
        fs::create_dir_all(data_dir)?;
        let path = data_dir.join(HOST_FILE);
        match fs::read(&path) {
            Ok(bytes) => {
                let mut value: serde_json::Value =
                    serde_json::from_slice(&bytes).map_err(io::Error::other)?;
                if value["v"] == 2 {
                    if let Some(devices) = value["devices"].as_array_mut() {
                        for device in devices {
                            let record = device.as_object_mut().ok_or_else(|| {
                                io::Error::new(io::ErrorKind::InvalidData, "invalid device record")
                            })?;
                            record.insert("access".into(), serde_json::json!({"type": "full"}));
                        }
                    }
                    value["spaces"] = serde_json::json!([]);
                    value["v"] = 3.into();
                }
                let version = value["v"].as_u64();
                let (mut identity, upgraded) = if version == Some(VERSION.into()) {
                    let file: HostFile = serde_json::from_value(value).map_err(io::Error::other)?;
                    let identity = Self {
                        host_name: file.host_name,
                        secret_key: parse_secret_key(&file.secret_key)?,
                        devices: file.devices,
                        spaces: file.spaces,
                        policy_revision: file.policy_revision,
                        pairing_enabled: file.pairing_enabled,
                        group: file.group,
                        roles: file.roles,
                        left: file.left,
                        path,
                    };
                    (identity, false)
                } else if version.is_some_and(|v| OLDER_VERSIONS.contains(&v)) {
                    let file: OlderHostFile =
                        serde_json::from_value(value).map_err(io::Error::other)?;
                    let roles = older_roles(&file, control_enabled(data_dir));
                    let mut group = file.group;
                    if let Some(group) = &mut group {
                        upgrade_group(group, &file.devices);
                    }
                    let identity = Self {
                        host_name: file.host_name,
                        secret_key: parse_secret_key(&file.secret_key)?,
                        devices: file.devices,
                        spaces: file.spaces,
                        policy_revision: file.policy_revision,
                        pairing_enabled: file.pairing_enabled,
                        group,
                        roles,
                        left: Vec::new(),
                        path,
                    };
                    (identity, true)
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("{HOST_FILE} has unsupported version {}", value["v"]),
                    ));
                };
                if upgraded || identity.host_name != host_name {
                    identity.host_name = host_name.to_owned();
                    identity.save()?;
                }
                Ok(identity)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let identity = Self {
                    host_name: host_name.to_owned(),
                    secret_key: SecretKey::generate(),
                    devices: Vec::new(),
                    spaces: Vec::new(),
                    policy_revision: 0,
                    pairing_enabled: true,
                    group: None,
                    roles: MachineRoles::fresh(),
                    left: Vec::new(),
                    path,
                };
                identity.save()?;
                Ok(identity)
            }
            Err(error) => Err(error),
        }
    }

    pub fn secret_key(&self) -> &SecretKey {
        &self.secret_key
    }

    pub fn endpoint_id(&self) -> EndpointId {
        self.secret_key.public()
    }

    pub fn save(&self) -> io::Result<()> {
        let file = HostFile {
            v: VERSION,
            host_name: self.host_name.clone(),
            secret_key: encode_hex(&self.secret_key.to_bytes()),
            devices: self.devices.clone(),
            spaces: self.spaces.clone(),
            policy_revision: self.policy_revision,
            pairing_enabled: self.pairing_enabled,
            group: self.group.clone(),
            roles: self.roles,
            left: self.left.clone(),
        };
        write_private(&self.path, &serde_json::to_vec_pretty(&file)?)
    }

    pub fn is_paired(&self, id: &EndpointId) -> bool {
        let id = id.to_string();
        self.devices.iter().any(|device| device.id == id)
    }

    pub fn admit(&mut self, id: &EndpointId, name: String, platform: Option<String>) {
        let id = id.to_string();
        match self.devices.iter_mut().find(|device| device.id == id) {
            Some(device) => {
                device.name = name;
                device.platform = platform;
            }
            None => self.devices.push(DeviceRecord {
                id,
                name,
                platform,
                created_unix: now_unix(),
                access: DeviceGrant::Full,
                version: None,
            }),
        }
    }

    pub fn apply_group(&mut self, local: Option<&str>) -> Vec<String> {
        let Some(group) = &mut self.group else {
            return Vec::new();
        };
        let members = &group.state.devices;
        group.declined.retain(|declined| {
            members.iter().any(|device| {
                device.id == declined.id
                    && device.is_member()
                    && device.entry.counter == declined.counter
            })
        });
        let mut removed = Vec::new();
        for device in &group.state.devices {
            if Some(device.id.as_str()) == local {
                continue;
            }
            let listed = self
                .devices
                .iter()
                .position(|record| record.id == device.id);
            match (device.is_member(), listed) {
                (false, Some(index)) => {
                    self.devices.remove(index);
                    removed.push(device.id.clone());
                }
                (true, None) => {
                    if group
                        .declined
                        .iter()
                        .any(|declined| declined.id == device.id)
                    {
                        continue;
                    }
                    self.devices.push(DeviceRecord {
                        id: device.id.clone(),
                        name: device.name.clone(),
                        platform: device.platform.clone(),
                        created_unix: now_unix(),
                        access: DeviceGrant::Full,
                        version: device.version.clone(),
                    });
                }
                _ => {}
            }
        }
        removed
    }

    pub fn accepts(&self) -> MachineAccepts {
        MachineAccepts {
            threads: self.roles.takes_threads(),
            projects: self.roles.takes_projects(),
        }
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.devices.len();
        self.devices.retain(|device| device.id != id);
        self.devices.len() != before
    }
}

#[derive(Clone)]
pub struct DeviceIdentity {
    inner: Arc<DeviceInner>,
}

pub(crate) struct DeviceInner {
    pub(crate) secret_key: SecretKey,
    pub(crate) data_dir: PathBuf,
    details: Mutex<Details>,
    update: Mutex<tcode_protocol::UpdateWay>,
    pub(crate) lan: Mutex<crate::lan::LanOptions>,
    pub(crate) endpoint: crate::client::DeviceEndpoint,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Details {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    platform: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct DeviceFile {
    v: u32,
    secret_key: String,
    #[serde(flatten)]
    details: Details,
}

pub const DEVICE_FILE: &str = "device.json";

impl DeviceIdentity {
    pub fn load_or_create(data_dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(data_dir)?;
        let path = data_dir.join(DEVICE_FILE);
        let (secret_key, details) = match fs::read(&path) {
            Ok(bytes) => {
                let file: DeviceFile = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
                if file.v != 1 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("{DEVICE_FILE} has unsupported version {}", file.v),
                    ));
                }
                (parse_secret_key(&file.secret_key)?, file.details)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let secret_key = SecretKey::generate();
                let file = DeviceFile {
                    v: 1,
                    secret_key: encode_hex(&secret_key.to_bytes()),
                    details: Details::default(),
                };
                write_private(&path, &serde_json::to_vec_pretty(&file)?)?;
                (secret_key, Details::default())
            }
            Err(error) => return Err(error),
        };
        Ok(Self {
            inner: Arc::new(DeviceInner {
                secret_key,
                data_dir: data_dir.to_owned(),
                details: Mutex::new(details),
                update: Mutex::new(tcode_protocol::UpdateWay::new(
                    tcode_protocol::UpdateMode::NotifyOnly,
                )),
                lan: Mutex::new(crate::lan::LanOptions::default()),
                endpoint: crate::client::DeviceEndpoint::default(),
            }),
        })
    }

    pub fn endpoint_id(&self) -> EndpointId {
        self.inner.secret_key.public()
    }

    pub fn data_dir(&self) -> &Path {
        &self.inner.data_dir
    }

    pub fn claim(&self) -> crate::wire::DeviceClaim {
        let details = self.inner.details.lock().unwrap();
        crate::wire::DeviceClaim {
            name: details.name.clone().unwrap_or_else(|| "Tcode".into()),
            platform: details.platform.clone(),
            app_version: Some(tcode_protocol::app_version().into()),
        }
    }

    pub fn version(&self) -> tcode_protocol::BuildVersion {
        tcode_protocol::BuildVersion::this_build(self.inner.update.lock().unwrap().clone())
    }

    pub fn set_update_way(&self, update: tcode_protocol::UpdateWay) {
        *self.inner.update.lock().unwrap() = update;
    }

    pub fn set_details(&self, name: String, platform: Option<String>) {
        let mut details = self.inner.details.lock().unwrap();
        let next = Details {
            name: Some(name),
            platform,
        };
        if details.name == next.name && details.platform == next.platform {
            return;
        }
        *details = next.clone();
        let file = DeviceFile {
            v: 1,
            secret_key: encode_hex(&self.inner.secret_key.to_bytes()),
            details: next,
        };
        let result = serde_json::to_vec_pretty(&file)
            .map_err(io::Error::other)
            .and_then(|bytes| write_private(&self.inner.data_dir.join(DEVICE_FILE), &bytes));
        if let Err(error) = result {
            log::error!("could not write {DEVICE_FILE}: {error}");
        }
    }

    pub fn set_lan_options(&self, options: crate::lan::LanOptions) {
        *self.inner.lan.lock().unwrap() = options;
    }

    pub(crate) fn inner(&self) -> &DeviceInner {
        &self.inner
    }

    pub(crate) fn from_inner(inner: Arc<DeviceInner>) -> Self {
        Self { inner }
    }

    pub(crate) fn downgrade(&self) -> std::sync::Weak<DeviceInner> {
        Arc::downgrade(&self.inner)
    }
}

pub fn existing_device(
    data_dir: &Path,
) -> io::Result<Option<(EndpointId, crate::wire::DeviceClaim)>> {
    let Some(file) = read_json_if_present::<DeviceFile>(&data_dir.join(DEVICE_FILE))? else {
        return Ok(None);
    };
    let id = parse_secret_key(&file.secret_key)?.public();
    Ok(Some((
        id,
        crate::wire::DeviceClaim {
            name: file.details.name.unwrap_or_else(|| "Tcode".into()),
            platform: file.details.platform,
            app_version: Some(tcode_protocol::app_version().into()),
        },
    )))
}

pub fn existing_machine_id(data_dir: &Path) -> io::Result<Option<EndpointId>> {
    let Some(value) = read_json_if_present::<serde_json::Value>(&data_dir.join(HOST_FILE))? else {
        return Ok(None);
    };
    let secret_key = value["secret_key"]
        .as_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no secret key"))?;
    Ok(Some(parse_secret_key(secret_key)?.public()))
}

pub fn existing_machine_groups(data_dir: &Path) -> io::Result<Vec<tcode_client::host::LocalGroup>> {
    let Some(value) = read_json_if_present::<serde_json::Value>(&data_dir.join(HOST_FILE))? else {
        return Ok(Vec::new());
    };
    let Some(group) = value.get("group").filter(|group| !group.is_null()) else {
        return Ok(Vec::new());
    };
    let id = group["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid group id"))?;
    let name = group["name"]
        .as_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid group name"))?;
    Ok(vec![tcode_client::host::LocalGroup {
        id: id.to_owned(),
        name: name.to_owned(),
        direct: false,
    }])
}

pub(crate) fn read_if_present(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(crate) fn read_json_if_present<T: serde::de::DeserializeOwned>(
    path: &Path,
) -> io::Result<Option<T>> {
    read_if_present(path)?
        .map(|bytes| serde_json::from_slice(&bytes).map_err(io::Error::other))
        .transpose()
}

pub(crate) fn push_addrs(addrs: &mut Vec<String>, new: impl IntoIterator<Item = String>) {
    for addr in new {
        addrs.retain(|known| *known != addr);
        addrs.insert(0, addr);
    }
    addrs.truncate(tcode_client::pairing::MAX_ADDRS);
}

pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn parse_secret_key(hex: &str) -> io::Result<SecretKey> {
    let bytes: [u8; 32] = decode_hex_bytes(hex)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid secret key"))?;
    Ok(SecretKey::from_bytes(&bytes))
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn decode_hex_bytes(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    let (pairs, _) = hex.as_bytes().as_chunks::<2>();
    pairs
        .iter()
        .map(|pair| {
            let pair = std::str::from_utf8(pair).ok()?;
            u8::from_str_radix(pair, 16).ok()
        })
        .collect()
}

pub(crate) fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0_u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    let mut options = fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    use io::Write as _;
    let mut file = options.open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const C: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
    const PHONE: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const TABLET: &str = "2222222222222222222222222222222222222222222222222222222222222222";

    fn load(tag: &str, file: serde_json::Value, settings: Option<&str>) -> HostIdentity {
        let dir = std::env::temp_dir().join(format!(
            "tcode-identity-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(HOST_FILE), file.to_string()).unwrap();
        if let Some(settings) = settings {
            fs::write(dir.join("settings.json"), settings).unwrap();
        }
        let identity = HostIdentity::load_or_create(&dir, "Desk").unwrap();
        let written: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join(HOST_FILE)).unwrap()).unwrap();
        assert_eq!(written["v"], 7);
        let _ = fs::remove_dir_all(dir);
        identity
    }

    fn group() -> serde_json::Value {
        serde_json::json!({
            "id": "AAAAAAAAAAAAAAAAAAAAAA",
            "name": "Home",
            "machines": [{
                "id": A, "name": "Desk",
                "entry": {"state": "member", "counter": 1, "by": A, "changed_unix": 1}
            }],
            "devices": []
        })
    }

    fn file(version: u32, fields: serde_json::Value) -> serde_json::Value {
        let mut file = serde_json::json!({
            "v": version,
            "host_name": "Desk",
            "secret_key": "11".repeat(32),
            "devices": [],
            "spaces": [],
            "policy_revision": 3,
        });
        for (key, value) in fields.as_object().unwrap() {
            file[key] = value.clone();
        }
        file
    }

    fn roles(
        inbound: Inbound,
        accept_projects: bool,
        view_only: bool,
        accept_updates: bool,
        invisible: bool,
    ) -> MachineRoles {
        MachineRoles {
            inbound,
            listed: true,
            accept_projects,
            view_only,
            accept_updates,
            invisible,
        }
    }

    #[test]
    fn every_older_host_file_reads_as_the_roles_its_old_switches_meant() {
        let no_control = Some(r#"{"control":{"enabled":false}}"#);
        let cases = [
            (
                "in-group-operate",
                file(
                    6,
                    serde_json::json!({"group": group(), "accept_projects": true, "accept_updates": false, "pairing_enabled": false}),
                ),
                None,
                roles(Inbound::All, true, false, false, false),
                false,
            ),
            (
                "in-group-control-off",
                file(
                    6,
                    serde_json::json!({"group": group(), "accept_projects": true}),
                ),
                no_control,
                roles(Inbound::Off, true, false, true, false),
                true,
            ),
            (
                "in-group-threads-off",
                file(
                    6,
                    serde_json::json!({"group": group(), "accept_threads": false}),
                ),
                None,
                roles(Inbound::Off, false, false, true, false),
                true,
            ),
            (
                "in-group-view",
                file(
                    6,
                    serde_json::json!({"group": group(), "accept_projects": true, "device_access": "view"}),
                ),
                None,
                roles(Inbound::Off, false, true, true, false),
                true,
            ),
            (
                "in-group-none",
                file(
                    6,
                    serde_json::json!({"group": group(), "accept_projects": true, "accept_updates": false, "device_access": "none"}),
                ),
                None,
                roles(Inbound::Off, false, false, false, true),
                true,
            ),
            (
                "alone-operate",
                file(5, serde_json::json!({"accept_projects": true})),
                None,
                roles(Inbound::All, true, false, true, false),
                true,
            ),
            (
                "alone-operate-control-off",
                file(6, serde_json::json!({})),
                no_control,
                roles(Inbound::Off, false, false, true, false),
                true,
            ),
            (
                "alone-view",
                file(
                    6,
                    serde_json::json!({"accept_projects": true, "device_access": "view"}),
                ),
                None,
                roles(Inbound::Off, false, false, true, false),
                true,
            ),
            (
                "alone-none",
                file(6, serde_json::json!({"device_access": "none"})),
                None,
                roles(Inbound::Off, false, false, true, false),
                true,
            ),
            (
                "version-3",
                file(3, serde_json::json!({"pairing_enabled": false})),
                None,
                roles(Inbound::All, false, false, true, false),
                false,
            ),
            (
                "version-2",
                serde_json::json!({
                    "v": 2, "host_name": "Desk", "secret_key": "11".repeat(32),
                    "devices": [{"id": PHONE, "name": "Phone", "created_unix": 1}],
                }),
                None,
                roles(Inbound::All, false, false, true, false),
                true,
            ),
        ];
        for (tag, older, settings, expected, invites) in cases {
            let identity = load(tag, older, settings);
            assert_eq!(identity.roles, expected, "{tag}");
            assert_eq!(identity.pairing_enabled, invites, "{tag}");
        }
    }

    #[test]
    fn a_fresh_machine_starts_open_to_its_group() {
        let dir = std::env::temp_dir().join(format!(
            "tcode-identity-fresh-{}-{}",
            std::process::id(),
            now_unix()
        ));
        let identity = HostIdentity::load_or_create(&dir, "Desk").unwrap();
        assert_eq!(identity.roles, MachineRoles::fresh());
        assert_eq!(
            identity.roles,
            roles(Inbound::All, true, false, true, false)
        );
        assert!(identity.pairing_enabled);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn an_older_roster_upgrades_its_rows_and_keeps_only_declines_still_standing() {
        let entry = |state: &str, counter: u64, by: &str| serde_json::json!({"state": state, "counter": counter, "by": by, "changed_unix": 1});
        let older = file(
            6,
            serde_json::json!({
                "devices": [{"id": TABLET, "name": "Tablet", "created_unix": 1, "access": {"type": "full"}}],
                "group": {
                    "id": "AAAAAAAAAAAAAAAAAAAAAA",
                    "name": "Home",
                    "machines": [
                        {"id": A, "name": "Desk", "entry": entry("member", 1, A)},
                        {"id": C, "name": "Old", "entry": entry("removed", 4, A)}
                    ],
                    "devices": [
                        {"id": PHONE, "name": "Phone", "entry": entry("member", 2, C)},
                        {"id": TABLET, "name": "Tablet", "entry": entry("member", 3, C)}
                    ],
                    "declined": [{"id": PHONE, "counter": 2}, {"id": TABLET, "counter": 3}]
                }
            }),
        );
        let mut identity = load("roster", older, None);
        let group = identity.group.as_ref().unwrap();
        assert!(group.state.is_member_machine(A));
        assert!(!group.state.is_member_machine(C));
        assert_eq!(group.state.machine(C).unwrap().standing.removals[A], 4);
        assert_eq!(
            group
                .declined
                .iter()
                .map(|declined| declined.id.as_str())
                .collect::<Vec<_>>(),
            [PHONE],
            "the tablet was admitted here after all"
        );

        identity.apply_group(None);
        assert!(!identity.devices.iter().any(|device| device.id == PHONE));
        let group = identity.group.as_mut().unwrap();
        group.state.admit_device(PHONE, "Phone", None, C, None);
        identity.apply_group(None);
        assert!(
            identity.devices.iter().any(|device| device.id == PHONE),
            "a new pairing of a declined device is admitted"
        );
        assert!(identity.group.as_ref().unwrap().declined.is_empty());
    }
}

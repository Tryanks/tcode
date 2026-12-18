use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use iroh::{EndpointId, SecretKey};
use serde::{Deserialize, Serialize};
use tcode_protocol::GroupDeviceAccess;

use crate::group::{Declined, DeviceVersion, GroupRecord, MachineAccepts, Membership};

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
    pub accept_threads: bool,
    pub accept_projects: bool,
    pub accept_updates: bool,
    pub device_access: GroupDeviceAccess,
    path: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct HostFile {
    v: u32,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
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

const VERSION: u32 = 6;
const READ_VERSIONS: [u32; 4] = [3, 4, 5, VERSION];

fn enabled() -> bool {
    true
}

pub const HOST_FILE: &str = "traverse.json";

impl HostIdentity {
    pub fn load_or_create(data_dir: &Path, host_name: &str) -> io::Result<Self> {
        fs::create_dir_all(data_dir)?;
        let path = data_dir.join(HOST_FILE);
        match fs::read(&path) {
            Ok(bytes) => {
                let mut value: serde_json::Value =
                    serde_json::from_slice(&bytes).map_err(io::Error::other)?;
                let migrated = value["v"] == 2;
                if migrated {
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
                let file: HostFile = serde_json::from_value(value).map_err(io::Error::other)?;
                if !READ_VERSIONS.contains(&file.v) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("{HOST_FILE} has unsupported version {}", file.v),
                    ));
                }
                let mut identity = Self {
                    host_name: file.host_name,
                    secret_key: parse_secret_key(&file.secret_key)?,
                    devices: file.devices,
                    spaces: file.spaces,
                    policy_revision: file.policy_revision,
                    pairing_enabled: file.pairing_enabled,
                    group: file.group,
                    accept_threads: file.accept_threads,
                    accept_projects: file.accept_projects,
                    accept_updates: file.accept_updates,
                    device_access: file.device_access,
                    path,
                };
                if migrated || identity.host_name != host_name {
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
                    accept_threads: true,
                    accept_projects: false,
                    accept_updates: true,
                    device_access: GroupDeviceAccess::Operate,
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
            accept_threads: self.accept_threads,
            accept_projects: self.accept_projects,
            accept_updates: self.accept_updates,
            device_access: self.device_access,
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

    pub fn apply_group(&mut self, accept_new: bool, local: Option<&str>) -> Vec<String> {
        let Some(group) = &mut self.group else {
            return Vec::new();
        };
        let mut removed = Vec::new();
        for device in &group.state.devices {
            if Some(device.id.as_str()) == local {
                continue;
            }
            let listed = self
                .devices
                .iter()
                .position(|record| record.id == device.id);
            match (device.entry.state, listed) {
                (Membership::Removed, Some(index)) => {
                    self.devices.remove(index);
                    removed.push(device.id.clone());
                }
                (Membership::Member, None) => {
                    let declined = group.declined.iter().any(|declined| {
                        declined.id == device.id && declined.counter == device.entry.counter
                    });
                    if declined {
                        continue;
                    }
                    if !accept_new {
                        group.declined.retain(|declined| declined.id != device.id);
                        group.declined.push(Declined {
                            id: device.id.clone(),
                            counter: device.entry.counter,
                        });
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
        let members = &group.state.devices;
        group.declined.retain(|declined| {
            members.iter().any(|device| {
                device.id == declined.id
                    && device.entry.counter == declined.counter
                    && device.entry.is_member()
            })
        });
        removed
    }

    pub fn group_device_access(&self) -> GroupDeviceAccess {
        if self.group.is_some() {
            self.device_access
        } else {
            GroupDeviceAccess::Operate
        }
    }

    pub fn accepts(&self) -> MachineAccepts {
        let operate = self.group_device_access() == GroupDeviceAccess::Operate;
        MachineAccepts {
            threads: operate && self.accept_threads,
            projects: operate && self.accept_projects,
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

pub fn existing_machine_group(data_dir: &Path) -> io::Result<Option<(String, String)>> {
    let Some(value) = read_json_if_present::<serde_json::Value>(&data_dir.join(HOST_FILE))? else {
        return Ok(None);
    };
    let Some(group) = value.get("group").filter(|group| !group.is_null()) else {
        return Ok(None);
    };
    let id = group["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid group id"))?;
    let name = group["name"]
        .as_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid group name"))?;
    Ok(Some((id.to_owned(), name.to_owned())))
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

    #[test]
    fn a_version_5_file_loads_with_the_group_switches_at_their_defaults() {
        let dir = std::env::temp_dir().join(format!(
            "tcode-identity-v5-{}-{}",
            std::process::id(),
            now_unix()
        ));
        fs::create_dir_all(&dir).unwrap();
        let key = "11".repeat(32);
        let file = serde_json::json!({
            "v": 5,
            "host_name": "Desk",
            "secret_key": key,
            "devices": [{"id": "phone", "name": "Phone", "created_unix": 1, "access": {"type": "full"}}],
            "spaces": [],
            "policy_revision": 3,
            "pairing_enabled": true,
            "group": {
                "id": "AAAAAAAAAAAAAAAAAAAAAA",
                "name": "Home",
                "machines": [{
                    "id": "aa",
                    "name": "Desk",
                    "entry": {"state": "member", "counter": 1, "by": "aa", "changed_unix": 1}
                }],
                "devices": []
            }
        });
        fs::write(dir.join(HOST_FILE), file.to_string()).unwrap();

        let identity = HostIdentity::load_or_create(&dir, "Desk").unwrap();
        assert!(identity.accept_threads);
        assert!(!identity.accept_projects);
        assert_eq!(identity.group_device_access(), GroupDeviceAccess::Operate);
        assert_eq!(
            identity.group.as_ref().unwrap().state.machines[0].label,
            None
        );
        assert_eq!(identity.devices.len(), 1);

        identity.save().unwrap();
        let written: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join(HOST_FILE)).unwrap()).unwrap();
        assert_eq!(written["v"], 6);
        let _ = fs::remove_dir_all(dir);
    }
}

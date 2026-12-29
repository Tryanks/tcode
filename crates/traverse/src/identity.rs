use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use iroh::{EndpointId, SecretKey};
use serde::{Deserialize, Serialize};
use tcode_protocol::{GroupDeviceAccess, Inbound, MachineRoles};

use crate::group::{DeviceVersion, GroupRecord, GroupState, LeftGroup};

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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paired: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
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
    pub groups: Vec<GroupRecord>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    groups: Vec<GroupRecord>,
    roles: MachineRoles,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    left: Vec<LeftGroup>,
}

#[derive(Deserialize)]
struct SingleGroupHostFile {
    host_name: String,
    secret_key: String,
    devices: Vec<DeviceRecord>,
    spaces: Vec<SpaceRecord>,
    policy_revision: u64,
    pairing_enabled: bool,
    #[serde(default)]
    group: Option<GroupRecord>,
    roles: MachineRoles,
    #[serde(default)]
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

const VERSION: u32 = 8;
const SINGLE_GROUP_VERSION: u64 = 7;
const OLDER_VERSIONS: [u64; 4] = [3, 4, 5, 6];

fn enabled() -> bool {
    true
}

pub const HOST_FILE: &str = "traverse.json";

fn setting(data_dir: &Path, read: impl Fn(&serde_json::Value) -> bool) -> bool {
    match read_json_if_present::<serde_json::Value>(&data_dir.join("settings.json")) {
        Ok(settings) => read(&settings.unwrap_or_default()),
        Err(error) => {
            log::warn!("reading settings.json while upgrading {HOST_FILE}: {error}");
            false
        }
    }
}

fn control_enabled(data_dir: &Path) -> bool {
    setting(data_dir, |settings| {
        settings["control"]["enabled"].as_bool().unwrap_or(true)
    })
}

fn desktop_hosting(data_dir: &Path) -> bool {
    setting(data_dir, |settings| {
        settings["remote_hosting_enabled"]
            .as_bool()
            .unwrap_or(false)
    })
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

impl OlderHostFile {
    fn with_roles(self, control: bool) -> SingleGroupHostFile {
        let roles = older_roles(&self, control);
        let mut group = self.group;
        if let Some(group) = &mut group {
            upgrade_group(group, &self.devices);
        }
        SingleGroupHostFile {
            host_name: self.host_name,
            secret_key: self.secret_key,
            devices: self.devices,
            spaces: self.spaces,
            policy_revision: self.policy_revision,
            pairing_enabled: self.pairing_enabled,
            group,
            roles,
            left: Vec::new(),
        }
    }
}

impl SingleGroupHostFile {
    fn with_groups(self, accepts_connections: bool, path: PathBuf) -> io::Result<HostIdentity> {
        let secret_key = parse_secret_key(&self.secret_key)?;
        let this = secret_key.public().to_string();
        let mut devices = self.devices;
        for device in &mut devices {
            let row = self
                .group
                .as_ref()
                .filter(|_| device.access == DeviceGrant::Full)
                .and_then(|group| Some((&group.state.id, group.state.device(&device.id)?)))
                .filter(|(_, row)| row.is_member());
            device.paired = row.is_none_or(|(_, row)| row.brought_by.as_ref() == Some(&this));
            device.groups = row.map(|(group, _)| group.clone()).into_iter().collect();
        }
        let mut spaces = self.spaces;
        if !self.pairing_enabled {
            for space in &mut spaces {
                space.link_enabled = false;
            }
        }
        Ok(HostIdentity {
            host_name: self.host_name,
            secret_key,
            devices,
            spaces,
            policy_revision: self.policy_revision,
            groups: self.group.into_iter().collect(),
            roles: MachineRoles {
                listed: true,
                invisible: self.roles.invisible || !accepts_connections,
                ..self.roles
            },
            left: self.left,
            path,
        })
    }
}

impl HostIdentity {
    pub fn load_or_create(
        data_dir: &Path,
        host_name: &str,
        open_by_default: bool,
    ) -> io::Result<Self> {
        fs::create_dir_all(data_dir)?;
        let path = data_dir.join(HOST_FILE);
        let Some(mut value) = read_json_if_present::<serde_json::Value>(&path)? else {
            let identity = Self {
                host_name: host_name.to_owned(),
                secret_key: SecretKey::generate(),
                devices: Vec::new(),
                spaces: Vec::new(),
                policy_revision: 0,
                groups: Vec::new(),
                roles: MachineRoles {
                    invisible: !open_by_default,
                    ..MachineRoles::fresh()
                },
                left: Vec::new(),
                path,
            };
            identity.save()?;
            return Ok(identity);
        };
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
        let single_group = match value["v"].as_u64() {
            Some(version) if version == u64::from(VERSION) => None,
            Some(SINGLE_GROUP_VERSION) => {
                Some(serde_json::from_value(value.clone()).map_err(io::Error::other)?)
            }
            Some(version) if OLDER_VERSIONS.contains(&version) => Some(
                serde_json::from_value::<OlderHostFile>(value.clone())
                    .map_err(io::Error::other)?
                    .with_roles(control_enabled(data_dir)),
            ),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{HOST_FILE} has unsupported version {}", value["v"]),
                ));
            }
        };
        let upgraded = single_group.is_some();
        let mut identity = match single_group {
            Some(file) => SingleGroupHostFile::with_groups(
                file,
                open_by_default || desktop_hosting(data_dir),
                path,
            )?,
            None => {
                let file: HostFile = serde_json::from_value(value).map_err(io::Error::other)?;
                Self {
                    host_name: file.host_name,
                    secret_key: parse_secret_key(&file.secret_key)?,
                    devices: file.devices,
                    spaces: file.spaces,
                    policy_revision: file.policy_revision,
                    groups: file.groups,
                    roles: file.roles,
                    left: file.left,
                    path,
                }
            }
        };
        if upgraded || identity.host_name != host_name {
            identity.host_name = host_name.to_owned();
            identity.save()?;
        }
        Ok(identity)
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
            groups: self.groups.clone(),
            roles: self.roles,
            left: self.left.clone(),
        };
        write_private(&self.path, &serde_json::to_vec_pretty(&file)?)
    }

    pub fn device(&self, id: &str) -> Option<&DeviceRecord> {
        self.devices.iter().find(|device| device.id == id)
    }

    pub fn device_mut(&mut self, id: &str) -> Option<&mut DeviceRecord> {
        self.devices.iter_mut().find(|device| device.id == id)
    }

    pub fn group(&self, id: &str) -> Option<&GroupRecord> {
        self.groups.iter().find(|group| group.state.id == id)
    }

    pub fn group_mut(&mut self, id: &str) -> Option<&mut GroupRecord> {
        self.groups.iter_mut().find(|group| group.state.id == id)
    }

    pub fn groups_with<'a>(&'a self, machine: &'a str) -> impl Iterator<Item = &'a GroupRecord> {
        self.groups
            .iter()
            .filter(move |group| group.state.is_member_machine(machine))
    }

    pub fn roles_towards(&self, group: &GroupRecord) -> MachineRoles {
        self.roles.towards(group.access)
    }

    pub fn device_roles(&self, device: &DeviceRecord) -> MachineRoles {
        let direct = device.paired.then_some(self.roles);
        self.groups
            .iter()
            .filter(|group| device.groups.contains(&group.state.id))
            .map(|group| self.roles_towards(group))
            .chain(direct)
            .reduce(MachineRoles::most_open)
            .unwrap_or(MachineRoles {
                invisible: true,
                ..MachineRoles::default()
            })
    }

    pub fn pair(&mut self, id: &str, name: String, platform: Option<String>, access: DeviceGrant) {
        match self.device_mut(id) {
            Some(device) => {
                device.name = name;
                device.platform = platform;
                device.paired = true;
            }
            None => self.devices.push(DeviceRecord {
                id: id.to_owned(),
                name,
                platform,
                created_unix: now_unix(),
                access,
                version: None,
                paired: true,
                groups: Vec::new(),
            }),
        }
    }

    pub fn apply_groups(&mut self, local: Option<&str>) {
        for group in &mut self.groups {
            let state = &group.state;
            group.declined.retain(|declined| {
                state.device(&declined.id).is_some_and(|device| {
                    device.is_member() && device.entry.counter == declined.counter
                })
            });
        }
        let admits = |group: &GroupRecord, device: &str| {
            !group.declines(device)
                && group
                    .state
                    .device(device)
                    .is_some_and(|row| row.is_member())
        };
        for device in &mut self.devices {
            device.groups = if device.access == DeviceGrant::Full {
                self.groups
                    .iter()
                    .filter(|group| admits(group, &device.id))
                    .map(|group| group.state.id.clone())
                    .collect()
            } else {
                Vec::new()
            };
        }
        self.devices
            .retain(|device| device.paired || !device.groups.is_empty());
        for group in &self.groups {
            for row in &group.state.devices {
                if Some(row.id.as_str()) == local || !admits(group, &row.id) {
                    continue;
                }
                let id = group.state.id.clone();
                match self.devices.iter_mut().find(|device| device.id == row.id) {
                    Some(device) => {
                        if device.access == DeviceGrant::Full && !device.groups.contains(&id) {
                            device.groups.push(id);
                        }
                    }
                    None => self.devices.push(DeviceRecord {
                        id: row.id.clone(),
                        name: row.name.clone(),
                        platform: row.platform.clone(),
                        created_unix: now_unix(),
                        access: DeviceGrant::Full,
                        version: row.version.clone(),
                        paired: false,
                        groups: vec![id],
                    }),
                }
            }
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
    let groups: Vec<GroupState> = match value.get("groups") {
        Some(groups) => serde_json::from_value(groups.clone()).map_err(io::Error::other)?,
        None => Vec::new(),
    };
    Ok(groups
        .into_iter()
        .map(|group| tcode_client::host::LocalGroup {
            name: group.display_name(),
            direct: group.is_direct(),
            id: group.id,
        })
        .collect())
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
    use tcode_protocol::GroupAccess;

    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const C: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
    const PHONE: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const TABLET: &str = "2222222222222222222222222222222222222222222222222222222222222222";

    fn load(
        tag: &str,
        file: serde_json::Value,
        settings: Option<&str>,
        open_by_default: bool,
    ) -> HostIdentity {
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
        let identity = HostIdentity::load_or_create(&dir, "Desk", open_by_default).unwrap();
        let written: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join(HOST_FILE)).unwrap()).unwrap();
        assert_eq!(written["v"], 8);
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
                    serde_json::json!({"group": group(), "accept_projects": true, "accept_updates": false}),
                ),
                None,
                roles(Inbound::All, true, false, false, false),
            ),
            (
                "in-group-control-off",
                file(
                    6,
                    serde_json::json!({"group": group(), "accept_projects": true}),
                ),
                no_control,
                roles(Inbound::Off, true, false, true, false),
            ),
            (
                "in-group-threads-off",
                file(
                    6,
                    serde_json::json!({"group": group(), "accept_threads": false}),
                ),
                None,
                roles(Inbound::Off, false, false, true, false),
            ),
            (
                "in-group-view",
                file(
                    6,
                    serde_json::json!({"group": group(), "accept_projects": true, "device_access": "view"}),
                ),
                None,
                roles(Inbound::Off, false, true, true, false),
            ),
            (
                "in-group-none",
                file(
                    6,
                    serde_json::json!({"group": group(), "accept_projects": true, "accept_updates": false, "device_access": "none"}),
                ),
                None,
                roles(Inbound::Off, false, false, false, true),
            ),
            (
                "alone-operate",
                file(5, serde_json::json!({"accept_projects": true})),
                None,
                roles(Inbound::All, true, false, true, false),
            ),
            (
                "alone-operate-control-off",
                file(6, serde_json::json!({})),
                no_control,
                roles(Inbound::Off, false, false, true, false),
            ),
            (
                "alone-view",
                file(
                    6,
                    serde_json::json!({"accept_projects": true, "device_access": "view"}),
                ),
                None,
                roles(Inbound::Off, false, false, true, false),
            ),
            (
                "alone-none",
                file(6, serde_json::json!({"device_access": "none"})),
                None,
                roles(Inbound::Off, false, false, true, false),
            ),
            (
                "version-3",
                file(3, serde_json::json!({})),
                None,
                roles(Inbound::All, false, false, true, false),
            ),
            (
                "version-2",
                serde_json::json!({
                    "v": 2, "host_name": "Desk", "secret_key": "11".repeat(32),
                    "devices": [{"id": PHONE, "name": "Phone", "created_unix": 1}],
                }),
                None,
                roles(Inbound::All, false, false, true, false),
            ),
        ];
        for (tag, older, settings, expected) in cases {
            let identity = load(tag, older, settings, true);
            assert_eq!(identity.roles, expected, "{tag}");
        }
    }

    #[test]
    fn a_fresh_machine_starts_closed_unless_it_is_there_to_be_reached() {
        for (tag, open_by_default) in [("desktop", false), ("headless", true)] {
            let dir = std::env::temp_dir().join(format!(
                "tcode-identity-fresh-{tag}-{}-{}",
                std::process::id(),
                now_unix()
            ));
            let identity = HostIdentity::load_or_create(&dir, "Desk", open_by_default).unwrap();
            assert_eq!(
                identity.roles,
                roles(Inbound::All, true, false, true, !open_by_default),
                "{tag}"
            );
            assert!(identity.groups.is_empty());
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_single_group_file_keeps_its_group_its_devices_sources_and_what_was_closed() {
        let this = parse_secret_key(&"11".repeat(32))
            .unwrap()
            .public()
            .to_string();
        let member = |id: &str, brought_by: &str| {
            serde_json::json!({
                "id": id, "name": "Device", "brought_by": brought_by,
                "entry": {"state": "member", "counter": 1, "by": A, "changed_unix": 1},
                "admission": {"by": A}
            })
        };
        let device = |id: &str| serde_json::json!({"id": id, "name": "Device", "created_unix": 1, "access": {"type": "full"}});
        let single = |pairing: bool| {
            let mut home = group();
            home["devices"] = serde_json::json!([member(PHONE, &this), member(TABLET, A)]);
            file(
                7,
                serde_json::json!({
                    "devices": [device(PHONE), device(TABLET), device(C)],
                    "spaces": [{
                        "id": "s", "name": "Shared", "created_unix": 1, "project_ids": [],
                        "secret": "x", "link_enabled": true, "link_failures": 0
                    }],
                    "pairing_enabled": pairing,
                    "group": home,
                    "roles": {
                        "inbound": "read_only", "listed": false, "accept_projects": true,
                        "view_only": false, "accept_updates": false, "invisible": false
                    }
                }),
            )
        };
        let hosting = Some(r#"{"remote_hosting_enabled":true}"#);

        let open = load("v7-open", single(true), hosting, false);
        assert_eq!(
            open.roles,
            roles(Inbound::ReadOnly, true, false, false, false)
        );
        let [home] = &open.groups[..] else {
            panic!("one group: {:?}", open.groups);
        };
        assert_eq!(home.access, GroupAccess::default());
        let sources: Vec<_> = open
            .devices
            .iter()
            .map(|device| (device.id.as_str(), device.paired, device.groups.len()))
            .collect();
        assert_eq!(
            sources,
            [(PHONE, true, 1), (TABLET, false, 1), (C, true, 0)]
        );
        assert!(open.spaces[0].link_enabled);

        let closed = load("v7-closed", single(false), None, false);
        assert!(closed.roles.invisible, "remote connection was off");
        assert!(
            !closed.spaces[0].link_enabled,
            "a link the pairing switch had stopped stays stopped"
        );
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
        let mut identity = load("roster", older, None, true);
        let group = &identity.groups[0];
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

        identity.apply_groups(None);
        assert!(!identity.devices.iter().any(|device| device.id == PHONE));
        let group = &mut identity.groups[0];
        group.state.admit_device(PHONE, "Phone", None, C, None);
        identity.apply_groups(None);
        assert!(
            identity.devices.iter().any(|device| device.id == PHONE),
            "a new pairing of a declined device is admitted"
        );
        assert!(identity.groups[0].declined.is_empty());
    }
}

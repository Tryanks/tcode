use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tcode_client::pairing::{MAX_ADDRS, MAX_TRAVERSE, valid_host_id};
use tcode_protocol::{BuildVersion, GroupAccess, GroupDeviceAccess, Hidden, Inbound};
use unicode_segmentation::UnicodeSegmentation as _;

pub const ALPN_GROUP: &[u8] = b"tcode/group/1";
pub const MAX_GROUP_LINE: usize = 512 * 1024;
pub const MAX_ROSTER_LINE: usize = 64 * 1024;
const STANDING_SINCE: u32 = 45;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Membership {
    Member,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub state: Membership,
    pub counter: u64,
    pub by: String,
    pub changed_unix: u64,
}

impl Entry {
    fn rank(&self) -> (u64, bool, &str) {
        (self.counter, self.state == Membership::Removed, &self.by)
    }

    pub fn is_member(&self) -> bool {
        self.state == Membership::Member
    }

    fn next(&self, state: Membership, by: &str) -> Self {
        Self {
            state,
            counter: self.counter.saturating_add(1),
            by: by.to_owned(),
            changed_unix: crate::identity::now_unix(),
        }
    }

    fn first(state: Membership, by: &str) -> Self {
        Self {
            state,
            counter: 0,
            by: by.to_owned(),
            changed_unix: 0,
        }
        .next(state, by)
    }

    fn settle(&mut self, member: bool, by: &str) -> bool {
        if self.is_member() == member {
            return false;
        }
        let state = if member {
            Membership::Member
        } else {
            Membership::Removed
        };
        *self = self.next(state, by);
        true
    }
}

pub type Counts = BTreeMap<String, u64>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Standing {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub removals: Counts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission: Option<Admission>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Admission {
    pub by: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub seen: Counts,
}

impl Admission {
    fn covers(&self, removals: &Counts) -> bool {
        removals
            .iter()
            .all(|(by, count)| self.seen.get(by).is_some_and(|seen| seen >= count))
    }

    fn rank<'a>(&'a self, removals: &Counts) -> (bool, u64, &'a Counts, &'a str) {
        (
            self.covers(removals),
            self.seen
                .values()
                .fold(0, |sum, count| sum.saturating_add(*count)),
            &self.seen,
            &self.by,
        )
    }
}

impl Standing {
    fn is_unstated(&self) -> bool {
        self.removals.is_empty() && self.admission.is_none()
    }

    pub fn is_member(&self) -> bool {
        self.admission
            .as_ref()
            .is_some_and(|admission| admission.covers(&self.removals))
    }

    pub fn is_removed(&self) -> bool {
        !self.removals.is_empty() && !self.is_member()
    }

    fn from_entry(entry: &Entry) -> Self {
        match entry.state {
            Membership::Member => Self {
                removals: Counts::new(),
                admission: Some(Admission {
                    by: entry.by.clone(),
                    seen: Counts::new(),
                }),
            },
            Membership::Removed => Self {
                removals: Counts::from([(entry.by.clone(), entry.counter)]),
                admission: None,
            },
        }
    }

    fn removed_by(&mut self, by: &str, count: u64) {
        let known = self.removals.entry(by.to_owned()).or_default();
        *known = (*known).max(count);
    }

    fn offer(&mut self, admission: Admission) {
        let keep = match self.admission.take() {
            Some(ours) if ours.rank(&self.removals) >= admission.rank(&self.removals) => ours,
            _ => admission,
        };
        self.admission = Some(keep);
    }

    fn merge(&mut self, other: Standing) {
        for (by, count) in other.removals {
            self.removed_by(&by, count);
        }
        if let Some(admission) = other.admission {
            self.offer(admission);
        }
    }

    fn read_legacy(&mut self, id: &str, entry: &Entry, newer: bool, older_author: bool) {
        match entry.state {
            Membership::Removed if newer || older_author => {
                self.removed_by(&entry.by, entry.counter);
            }
            Membership::Removed => {}
            Membership::Member if !newer => {}
            Membership::Member if entry.by != id => self.offer(Admission {
                by: entry.by.clone(),
                seen: Counts::new(),
            }),
            Membership::Member => {}
        }
    }

    fn admit(&mut self, by: &str) {
        self.admission = Some(Admission {
            by: by.to_owned(),
            seen: self.removals.clone(),
        });
    }
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMachine {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traverse: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addrs: Vec<String>,
    pub entry: Entry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<MachineLabel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepts: Option<MachineAccepts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<MachineBuild>,
    #[serde(flatten)]
    pub standing: Standing,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inbound: Option<Inbound>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<Hidden>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<MachineLabel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub devices: Option<DevicesClaim>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicesClaim {
    pub access: GroupDeviceAccess,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineBuild {
    #[serde(default)]
    pub version: BuildVersion,
    #[serde(default)]
    pub updates: bool,
    #[serde(default)]
    pub counter: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceVersion {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    #[serde(default)]
    pub protocol_version: u32,
    #[serde(default)]
    pub seen_unix: u64,
}

impl DeviceVersion {
    pub fn same_build(&self, other: &Self) -> bool {
        (&self.app_version, self.protocol_version) == (&other.app_version, other.protocol_version)
    }

    pub fn newer(ours: Option<Self>, theirs: Option<Self>) -> Option<Self> {
        match (ours, theirs) {
            (Some(ours), Some(theirs)) if theirs.seen_unix > ours.seen_unix => Some(theirs),
            (ours, theirs) => ours.or(theirs),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineLabel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub counter: u64,
    pub by: String,
}

impl MachineLabel {
    fn rank(&self) -> (u64, &str) {
        (self.counter, &self.by)
    }

    fn set(label: &mut Option<Self>, text: Option<String>, by: &str) {
        *label = Some(Self {
            text,
            counter: label
                .as_ref()
                .map_or(1, |label| label.counter.saturating_add(1)),
            by: by.to_owned(),
        });
    }

    fn merge(ours: &mut Option<Self>, theirs: Option<Self>) -> bool {
        let newer = theirs
            .as_ref()
            .is_some_and(|theirs| ours.as_ref().is_none_or(|ours| theirs.rank() > ours.rank()));
        if newer {
            *ours = theirs;
        }
        newer
    }
}

fn text(label: &Option<MachineLabel>) -> Option<String> {
    label.as_ref()?.text.clone()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineAccepts {
    pub threads: bool,
    pub projects: bool,
}

impl GroupMachine {
    pub fn new(
        id: String,
        name: String,
        traverse: Vec<String>,
        relay: Option<String>,
        addrs: Vec<String>,
    ) -> Self {
        Self {
            id,
            name,
            traverse,
            relay,
            addrs,
            label: None,
            accepts: None,
            build: None,
            entry: Entry {
                state: Membership::Member,
                counter: 0,
                by: String::new(),
                changed_unix: 0,
            },
            standing: Standing::default(),
            revision: 0,
            inbound: None,
            hidden: None,
            icon: None,
            devices: None,
        }
    }

    pub fn label_text(&self) -> Option<String> {
        text(&self.label)
    }

    pub fn icon_text(&self) -> Option<String> {
        text(&self.icon)
    }

    pub fn is_member(&self) -> bool {
        self.standing.is_member()
    }

    fn older_sees(
        &self,
    ) -> (
        &str,
        &[String],
        &Option<String>,
        &[String],
        &Option<MachineAccepts>,
    ) {
        (
            &self.name,
            &self.traverse,
            &self.relay,
            &self.addrs,
            &self.accepts,
        )
    }

    fn take_attributes(&mut self, from: &GroupMachine) {
        self.name.clone_from(&from.name);
        self.traverse.clone_from(&from.traverse);
        self.relay.clone_from(&from.relay);
        self.addrs.clone_from(&from.addrs);
        self.accepts = from.accepts;
    }

    fn merge(&mut self, mut theirs: GroupMachine, older_author: bool) -> bool {
        let before = self.clone();
        MachineLabel::merge(&mut self.label, theirs.label.take());
        MachineLabel::merge(&mut self.icon, theirs.icon.take());
        if let Some(devices) = theirs.devices
            && self
                .devices
                .is_none_or(|ours| devices.revision > ours.revision)
        {
            self.devices = Some(devices);
        }
        let build = theirs.build.take();
        let newer = theirs.entry.rank() > self.entry.rank();
        if theirs.standing.is_unstated() {
            self.standing
                .read_legacy(&theirs.id, &theirs.entry, newer, older_author);
        } else {
            self.standing.merge(theirs.standing.clone());
        }
        let hidden = match (self.hidden, theirs.hidden) {
            (Some(_), None) => self.hidden,
            (None, Some(_)) => theirs.hidden,
            _ if theirs.revision > self.revision => theirs.hidden,
            _ => self.hidden,
        };
        if theirs.revision > self.revision {
            self.take_attributes(&theirs);
            self.revision = theirs.revision;
            self.inbound = theirs.inbound;
        } else if theirs.revision == 0 && self.revision == 0 && newer {
            self.take_attributes(&theirs);
        }
        self.hidden = hidden;
        if newer {
            self.entry = theirs.entry;
        }
        if let Some(build) = build
            && self
                .build
                .as_ref()
                .is_none_or(|ours| build.counter > ours.counter)
        {
            self.build = Some(build);
        }
        *self != before
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupDevice {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    pub entry: Entry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<DeviceVersion>,
    #[serde(flatten)]
    pub standing: Standing,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brought_by: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub window: bool,
}

impl GroupDevice {
    pub fn is_member(&self) -> bool {
        self.standing.is_member()
    }

    fn merge(&mut self, mut theirs: GroupDevice, older_author: bool) -> bool {
        let before = self.clone();
        let version = DeviceVersion::newer(self.version.take(), theirs.version.take());
        let newer = theirs.entry.rank() > self.entry.rank();
        if theirs.standing.is_unstated() {
            self.standing
                .read_legacy(&theirs.id, &theirs.entry, newer, older_author);
        } else {
            self.standing.merge(theirs.standing);
        }
        let provenance = [
            self.brought_by.take().map(|by| (by, self.window)),
            theirs.brought_by.map(|by| (by, theirs.window)),
        ]
        .into_iter()
        .flatten()
        .min();
        (self.brought_by, self.window) = match provenance {
            Some((by, window)) => (Some(by), window),
            None => (None, false),
        };
        if newer {
            self.name = theirs.name;
            self.platform = theirs.platform;
            self.entry = theirs.entry;
        }
        self.version = version;
        *self != before
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupState {
    pub id: String,
    pub name: String,
    pub machines: Vec<GroupMachine>,
    pub devices: Vec<GroupDevice>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub direct: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub promoted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<MachineLabel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Declined {
    pub id: String,
    pub counter: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupRecord {
    #[serde(flatten)]
    pub state: GroupState,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub declined: Vec<Declined>,
    #[serde(default)]
    pub access: GroupAccess,
}

impl GroupRecord {
    pub fn new(state: GroupState, access: GroupAccess) -> Self {
        Self {
            state,
            declined: Vec::new(),
            access,
        }
    }

    pub fn declines(&self, device: &str) -> bool {
        self.declined.iter().any(|declined| declined.id == device)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftGroup {
    pub id: String,
    pub name: String,
    pub row: GroupMachine,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machines: Vec<GroupMachine>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<GroupDevice>,
}

impl LeftGroup {
    pub fn new(group: &GroupState, id: &str) -> Option<Self> {
        Some(Self {
            id: group.id.clone(),
            name: group.name.clone(),
            row: group.machine(id)?.clone(),
            machines: group
                .machines
                .iter()
                .filter(|machine| machine.id != id)
                .cloned()
                .collect(),
            devices: group.devices.clone(),
        })
    }

    pub fn told(&self) -> GroupState {
        GroupState {
            machines: std::iter::once(&self.row)
                .chain(
                    self.machines
                        .iter()
                        .filter(|machine| machine.standing.is_removed()),
                )
                .cloned()
                .collect(),
            devices: self
                .devices
                .iter()
                .filter(|device| device.standing.is_removed())
                .cloned()
                .collect(),
            ..GroupState::new(self.id.clone(), self.name.clone())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterMachine {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traverse: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addrs: Vec<String>,
    pub member: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<BuildVersion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepts_updates: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<Hidden>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_access: Option<GroupDeviceAccess>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Roster {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub direct: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub machines: Vec<RosterMachine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoiningMachine {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub traverse: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addrs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<JoiningDevice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<Hidden>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoiningDevice {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub window: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GroupLine {
    Join {
        group: String,
        secret: String,
        machine: JoiningMachine,
    },
    Link {
        secret: String,
        machine: JoiningMachine,
    },
    Sync {
        state: GroupState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invitation: Option<SharedInvitation>,
    },
    Joined {
        state: GroupState,
    },
    Rejected {
        reason: GroupRejection,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedInvitation {
    pub url: String,
    pub expires_in_secs: u64,
    pub by: String,
    pub number: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupRejection {
    Invalid,
    Disabled,
    Busy,
    NotMember,
}

impl JoiningMachine {
    pub fn is_valid(&self) -> bool {
        valid_name(&self.name)
            && valid_hints(&self.traverse, self.relay.as_deref(), &self.addrs)
            && self.devices.iter().all(|device| {
                valid_host_id(&device.id)
                    && valid_name(&device.name)
                    && device
                        .platform
                        .as_deref()
                        .is_none_or(|platform| platform.len() <= 256)
            })
    }
}

pub fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
}

pub fn valid_icon(icon: &str) -> bool {
    (1..=2).contains(&icon.graphemes(true).count())
        && icon.len() <= 64
        && !icon.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn valid_hints(traverse: &[String], relay: Option<&str>, addrs: &[String]) -> bool {
    traverse.len() <= MAX_TRAVERSE
        && traverse.iter().all(|value| value.len() <= 512)
        && relay.is_none_or(|relay| relay.len() <= 512)
        && addrs.len() <= MAX_ADDRS
        && addrs
            .iter()
            .all(|addr| addr.parse::<std::net::SocketAddr>().is_ok())
}

fn removal_count(entry: &Entry, standing: &Standing) -> u64 {
    entry
        .counter
        .max(standing.removals.values().copied().max().unwrap_or(0))
        .saturating_add(1)
}

fn older_author(machines: &[GroupMachine], id: &str) -> bool {
    !machines
        .iter()
        .find(|machine| machine.id == id)
        .and_then(|machine| machine.build.as_ref())
        .is_some_and(|build| build.version.protocol_version >= STANDING_SINCE)
}

fn reassert(entry: &mut Entry, theirs: &Entry, by: &str) -> bool {
    if !theirs.is_member() || theirs.rank() <= entry.rank() {
        return false;
    }
    *entry = theirs.next(Membership::Removed, by);
    true
}

impl GroupState {
    pub fn new(id: String, name: String) -> Self {
        Self {
            id,
            name,
            machines: Vec::new(),
            devices: Vec::new(),
            direct: false,
            promoted: false,
            title: None,
        }
    }

    pub fn is_direct(&self) -> bool {
        self.direct && !self.promoted
    }

    pub fn display_name(&self) -> String {
        text(&self.title).unwrap_or_else(|| self.name.clone())
    }

    pub fn set_title(&mut self, title: String, by: &str) {
        MachineLabel::set(&mut self.title, Some(title), by);
    }

    pub fn adopt(mut state: GroupState, by: &str, inviter: &str) -> Self {
        if state
            .machine(inviter)
            .is_some_and(|machine| machine.standing.is_unstated())
        {
            state.upgrade();
        }
        let mut adopted = GroupState::new(state.id.clone(), state.name.clone());
        adopted.merge(state, by);
        adopted
    }

    pub fn rejoin(&mut self, left: LeftGroup, by: &str) {
        if let Some(known) = self.machines.iter_mut().find(|known| known.id == by)
            && let Some(admission) = &mut known.standing.admission
            && let Some(&own) = left.row.standing.removals.get(by)
        {
            let seen = admission.seen.entry(by.to_owned()).or_default();
            *seen = (*seen).max(own);
        }
        let mut machines = left.machines;
        machines.push(left.row);
        self.merge(
            GroupState {
                machines,
                devices: left.devices,
                ..GroupState::new(left.id, left.name)
            },
            by,
        );
    }

    pub fn machine(&self, id: &str) -> Option<&GroupMachine> {
        self.machines.iter().find(|machine| machine.id == id)
    }

    pub fn device(&self, id: &str) -> Option<&GroupDevice> {
        self.devices.iter().find(|device| device.id == id)
    }

    pub fn is_member_machine(&self, id: &str) -> bool {
        self.machine(id).is_some_and(GroupMachine::is_member)
    }

    pub fn member_machines(&self) -> impl Iterator<Item = &GroupMachine> {
        self.machines.iter().filter(|machine| machine.is_member())
    }

    pub fn upgrade(&mut self) {
        for machine in &mut self.machines {
            if machine.standing.is_unstated() {
                machine.standing = Standing::from_entry(&machine.entry);
            }
        }
        for device in &mut self.devices {
            if device.standing.is_unstated() {
                device.standing = Standing::from_entry(&device.entry);
            }
        }
    }

    pub fn admit_machine(&mut self, machine: GroupMachine, by: &str) {
        let known = match self
            .machines
            .iter()
            .position(|known| known.id == machine.id)
        {
            Some(index) => {
                let known = &mut self.machines[index];
                known.take_attributes(&machine);
                known
            }
            None => {
                self.machines.push(GroupMachine {
                    entry: Entry::first(Membership::Member, by),
                    ..machine
                });
                self.machines.last_mut().unwrap()
            }
        };
        known.standing.admit(by);
        known.entry = known.entry.next(Membership::Member, by);
    }

    pub fn remove_machine(&mut self, id: &str, by: &str) -> bool {
        let Some(known) = self.machines.iter_mut().find(|known| known.id == id) else {
            return false;
        };
        let count = removal_count(&known.entry, &known.standing);
        known.standing.removed_by(by, count);
        known.entry = Entry {
            counter: count - 1,
            ..known.entry.clone()
        }
        .next(Membership::Removed, by);
        let windows: Vec<String> = self
            .devices
            .iter()
            .filter(|device| {
                device.window && device.brought_by.as_deref() == Some(id) && device.is_member()
            })
            .map(|device| device.id.clone())
            .collect();
        for window in windows {
            self.remove_device(&window, by);
        }
        true
    }

    pub fn declare_hidden(&mut self, id: &str, hidden: Option<Hidden>) {
        if let Some(known) = self.machines.iter_mut().find(|known| known.id == id)
            && hidden.is_some()
            && known.hidden != hidden
        {
            known.hidden = hidden;
            known.revision += 1;
        }
    }

    pub fn admit_device(
        &mut self,
        id: &str,
        name: &str,
        platform: Option<&str>,
        by: &str,
        brought: Option<(&str, bool)>,
    ) {
        let device = match self.devices.iter().position(|device| device.id == id) {
            Some(index) => &mut self.devices[index],
            None => {
                self.devices.push(GroupDevice {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    platform: platform.map(str::to_owned),
                    entry: Entry::first(Membership::Member, by),
                    version: None,
                    standing: Standing::default(),
                    brought_by: brought.map(|(machine, _)| machine.to_owned()),
                    window: brought.is_some_and(|(_, window)| window),
                });
                self.devices.last_mut().unwrap()
            }
        };
        if let (None, Some((machine, window))) = (&device.brought_by, brought) {
            device.brought_by = Some(machine.to_owned());
            device.window = window;
        }
        device.name = name.to_owned();
        device.platform = platform.map(str::to_owned);
        device.standing.admit(by);
        device.entry = device.entry.next(Membership::Member, by);
    }

    pub fn remove_device(&mut self, id: &str, by: &str) -> bool {
        let Some(device) = self.devices.iter_mut().find(|device| device.id == id) else {
            return false;
        };
        let count = removal_count(&device.entry, &device.standing);
        device.standing.removed_by(by, count);
        device.entry = Entry {
            counter: count - 1,
            ..device.entry.clone()
        }
        .next(Membership::Removed, by);
        true
    }

    pub fn update_own(&mut self, this: &GroupMachine) -> bool {
        let Some(known) = self.machines.iter_mut().find(|known| known.id == this.id) else {
            return false;
        };
        let older_sees = known.older_sees() != this.older_sees();
        let access = |machine: &GroupMachine| machine.devices.map(|devices| devices.access);
        if !older_sees
            && (known.inbound, known.hidden, access(known))
                == (this.inbound, this.hidden, access(this))
        {
            return false;
        }
        known.take_attributes(this);
        known.inbound = this.inbound;
        known.hidden = this.hidden;
        known.revision = known.revision.saturating_add(1);
        known.devices = access(this).map(|access| DevicesClaim {
            access,
            revision: known.revision,
        });
        if older_sees {
            let state = known.entry.state;
            known.entry = known.entry.next(state, &this.id);
        }
        true
    }

    pub fn saw_device(&mut self, id: &str, version: &DeviceVersion) -> bool {
        let Some(device) = self.devices.iter_mut().find(|device| device.id == id) else {
            return false;
        };
        if device
            .version
            .as_ref()
            .is_some_and(|known| known.same_build(version))
        {
            return false;
        }
        device.version = Some(version.clone());
        true
    }

    pub fn set_build(&mut self, id: &str, version: BuildVersion, updates: bool) -> bool {
        let Some(machine) = self.machines.iter_mut().find(|machine| machine.id == id) else {
            return false;
        };
        if machine
            .build
            .as_ref()
            .is_some_and(|build| build.version == version && build.updates == updates)
        {
            return false;
        }
        machine.build = Some(MachineBuild {
            version,
            updates,
            counter: machine
                .build
                .as_ref()
                .map_or(1, |build| build.counter.saturating_add(1)),
        });
        true
    }

    pub fn set_label(&mut self, id: &str, text: Option<String>, by: &str) -> bool {
        let Some(machine) = self.machines.iter_mut().find(|machine| machine.id == id) else {
            return false;
        };
        MachineLabel::set(&mut machine.label, text, by);
        true
    }

    pub fn set_icon(&mut self, id: &str, icon: Option<String>, by: &str) -> bool {
        let Some(machine) = self.machines.iter_mut().find(|machine| machine.id == id) else {
            return false;
        };
        MachineLabel::set(&mut machine.icon, icon, by);
        true
    }

    pub fn merge(&mut self, other: GroupState, by: &str) -> bool {
        let kind = (self.direct, self.promoted);
        self.direct |= other.direct;
        self.promoted |= other.promoted;
        let mut changed = (self.direct, self.promoted) != kind;
        changed |= MachineLabel::merge(&mut self.title, other.title);
        for mut machine in other.machines {
            let older = older_author(&self.machines, &machine.entry.by);
            match self
                .machines
                .iter_mut()
                .find(|known| known.id == machine.id)
            {
                Some(known) => changed |= known.merge(machine, older),
                None => {
                    if machine.standing.is_unstated() && machine.entry.by != machine.id {
                        machine.standing = Standing::from_entry(&machine.entry);
                    }
                    self.machines.push(machine);
                    changed = true;
                }
            }
        }
        for mut device in other.devices {
            let older = older_author(&self.machines, &device.entry.by);
            match self.devices.iter_mut().find(|known| known.id == device.id) {
                Some(known) => changed |= known.merge(device, older),
                None => {
                    if device.standing.is_unstated() {
                        device.standing = Standing::from_entry(&device.entry);
                    }
                    self.devices.push(device);
                    changed = true;
                }
            }
        }
        changed | self.settle(by)
    }

    fn settle(&mut self, by: &str) -> bool {
        let mut changed = false;
        for machine in &mut self.machines {
            if !machine.standing.is_unstated() {
                changed |= machine.entry.settle(machine.standing.is_member(), by);
            }
        }
        for device in &mut self.devices {
            if !device.standing.is_unstated() {
                changed |= device.entry.settle(device.standing.is_member(), by);
            }
        }
        changed
    }

    pub fn reassert_removals(&mut self, theirs: &GroupState, by: &str) -> bool {
        let mut changed = false;
        for machine in self
            .machines
            .iter_mut()
            .filter(|known| known.standing.is_removed())
        {
            if let Some(their) = theirs.machine(&machine.id) {
                changed |= reassert(&mut machine.entry, &their.entry, by);
            }
        }
        for device in self
            .devices
            .iter_mut()
            .filter(|known| known.standing.is_removed())
        {
            if let Some(their) = theirs.device(&device.id) {
                changed |= reassert(&mut device.entry, &their.entry, by);
            }
        }
        changed
    }

    pub fn told_to_removed(&self, id: &str, theirs: &GroupState) -> Option<GroupState> {
        let machine = self
            .machine(id)
            .filter(|machine| machine.standing.is_removed())?;
        let devices: Vec<GroupDevice> = self
            .devices
            .iter()
            .filter(|device| device.standing.is_removed())
            .cloned()
            .collect();
        let devices_first = devices.iter().any(|device| {
            theirs
                .device(&device.id)
                .is_some_and(|their| their.entry.is_member())
        });
        Some(GroupState {
            machines: if devices_first {
                Vec::new()
            } else {
                vec![machine.clone()]
            },
            devices,
            ..GroupState::new(self.id.clone(), self.name.clone())
        })
    }

    pub fn learn_hints(&mut self, id: &str, relay: Option<String>, addrs: Vec<String>) -> bool {
        let Some(machine) = self.machines.iter_mut().find(|machine| machine.id == id) else {
            return false;
        };
        let before = (machine.relay.clone(), machine.addrs.clone());
        if relay.is_some() {
            machine.relay = relay;
        }
        crate::identity::push_addrs(&mut machine.addrs, addrs.into_iter().rev());
        (machine.relay.clone(), machine.addrs.clone()) != before
    }

    pub fn roster(&self) -> Roster {
        Roster {
            id: self.id.clone(),
            name: self.name.clone(),
            direct: self.is_direct(),
            title: text(&self.title),
            machines: self
                .machines
                .iter()
                .map(|machine| RosterMachine {
                    id: machine.id.clone(),
                    name: machine.name.clone(),
                    traverse: machine.traverse.clone(),
                    relay: machine.relay.clone(),
                    addrs: machine.addrs.clone(),
                    member: machine.is_member(),
                    label: machine.label_text(),
                    version: machine.build.as_ref().map(|build| build.version.clone()),
                    accepts_updates: machine.build.as_ref().map(|build| build.updates),
                    hidden: machine.hidden,
                    revision: machine.hidden.map(|_| machine.revision),
                    removed: Some(
                        machine
                            .standing
                            .removals
                            .values()
                            .fold(0, |sum: u64, count| sum.saturating_add(*count)),
                    ),
                    icon: machine.icon_text(),
                    device_access: machine.devices.map(|devices| devices.access),
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const C: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
    const X: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    const PHONE: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

    fn state() -> GroupState {
        GroupState::new("AAAAAAAAAAAAAAAAAAAAAA".into(), "Home".into())
    }

    fn row(id: &str) -> GroupMachine {
        GroupMachine::new(id.into(), "Machine".into(), Vec::new(), None, Vec::new())
    }

    fn with_machines(ids: &[&str]) -> GroupState {
        let mut st = state();
        for id in ids {
            st.admit_machine(row(id), A);
        }
        st
    }

    #[test]
    fn concurrent_changes_converge_on_the_removal_and_only_a_pairing_that_saw_it_wins() {
        let mut origin = state();
        origin.admit_device(PHONE, "Phone", None, A, None);
        let (on_a, mut on_b) = (origin.clone(), origin.clone());
        on_b.remove_device(PHONE, B);

        let mut a_then_b = on_a.clone();
        assert!(a_then_b.merge(on_b.clone(), A));
        let mut b_then_a = on_b;
        assert!(
            !b_then_a.merge(on_a.clone(), B),
            "the removal already outranks"
        );
        assert_eq!(a_then_b, b_then_a);
        assert!(!a_then_b.device(PHONE).unwrap().is_member());

        let mut stale = on_a;
        stale.admit_device(PHONE, "Phone", None, A, None);
        b_then_a.merge(stale, B);
        assert!(
            !b_then_a.device(PHONE).unwrap().is_member(),
            "a pairing that never saw the removal does not undo it"
        );

        a_then_b.admit_device(PHONE, "Phone", None, A, None);
        assert!(b_then_a.merge(a_then_b, B));
        assert!(b_then_a.device(PHONE).unwrap().is_member());
    }

    #[test]
    fn a_removal_is_not_undone_by_an_older_admission_that_wrote_more() {
        let mut on_a = with_machines(&[A, C, X]);
        let mut on_c = on_a.clone();
        let mut on_x = on_a.clone();

        for _ in 0..20 {
            let mut this = on_x.machine(X).unwrap().clone();
            this.addrs = vec![format!("10.0.0.{}:1", on_x.machine(X).unwrap().revision)];
            on_x.update_own(&this);
        }
        on_c.merge(on_x.clone(), C);
        on_x.remove_machine(X, X);
        on_c.merge(on_x, C);
        assert!(!on_c.is_member_machine(X), "X left through C");

        on_c.admit_machine(row(X), C);
        assert!(on_c.is_member_machine(X), "C took X back; X never heard");

        on_a.admit_machine(row(X), A);
        on_a.remove_machine(X, A);
        assert!(!on_a.is_member_machine(X));

        on_a.merge(on_c.clone(), A);
        assert!(
            !on_a.is_member_machine(X),
            "C's admission never saw A's removal, so X stays out until invited again"
        );
        on_c.merge(on_a.clone(), C);
        assert!(!on_c.is_member_machine(X));
        assert!(!on_a.machine(X).unwrap().entry.is_member());

        on_a.admit_machine(row(X), A);
        on_c.merge(on_a, C);
        assert!(
            on_c.is_member_machine(X),
            "a new invitation after both removals"
        );
    }

    #[test]
    fn a_removed_machine_refreshing_itself_stays_removed() {
        let origin = with_machines(&[A, B]);
        let (mut on_a, mut on_b) = (origin.clone(), origin);
        on_a.remove_machine(B, A);
        for port in 0..5 {
            let mut this = on_b.machine(B).unwrap().clone();
            this.addrs = vec![format!("10.0.0.2:{port}")];
            assert!(on_b.update_own(&this));
        }
        assert!(on_a.merge(on_b.clone(), A));
        let b = on_a.machine(B).unwrap();
        assert!(!b.is_member());
        assert_eq!(b.addrs, ["10.0.0.2:4"]);
        assert!(
            !b.entry.is_member() && b.entry.counter > on_b.machine(B).unwrap().entry.counter,
            "older members hear the removal again above the refresh"
        );
    }

    #[test]
    fn concurrent_labels_converge_and_a_later_clearing_wins() {
        let origin = with_machines(&[A, B]);
        let (mut on_a, mut on_b) = (origin.clone(), origin);
        assert!(
            on_a.set_label(A, Some("NAS".into()), A) && on_b.set_label(A, Some("Attic".into()), B)
        );

        let (mut a_then_b, mut b_then_a) = (on_a.clone(), on_b.clone());
        a_then_b.merge(on_b, A);
        b_then_a.merge(on_a, B);
        assert_eq!(a_then_b, b_then_a);

        a_then_b.set_label(A, None, A);
        assert!(b_then_a.merge(a_then_b.clone(), B));
        assert_eq!(a_then_b, b_then_a);
        assert_eq!(
            b_then_a.machine(A).unwrap().label.as_ref().unwrap().text,
            None
        );
    }

    fn older(machines: serde_json::Value, devices: serde_json::Value) -> GroupState {
        serde_json::from_value(serde_json::json!({
            "id": "AAAAAAAAAAAAAAAAAAAAAA",
            "name": "Home",
            "machines": machines,
            "devices": devices,
        }))
        .unwrap()
    }

    #[test]
    fn rows_from_an_older_member_are_read_as_admissions_removals_and_attributes() {
        let mut ours = with_machines(&[A, B]);
        ours.set_label(B, Some("Laptop".into()), A);
        ours.admit_device(PHONE, "Phone", None, A, None);
        assert!(ours.merge(
            older(
                serde_json::json!([{
                    "id": B, "name": "Renamed", "relay": "https://relay.example/",
                    "entry": {"state": "member", "counter": 7, "by": B, "changed_unix": 1}
                }]),
                serde_json::json!([{
                    "id": PHONE, "name": "Phone",
                    "entry": {"state": "removed", "counter": 9, "by": B, "changed_unix": 1}
                }])
            ),
            A
        ));
        let b = ours.machine(B).unwrap();
        assert_eq!(
            (
                b.name.as_str(),
                b.is_member(),
                b.label.as_ref().unwrap().text.as_deref()
            ),
            ("Renamed", true, Some("Laptop"))
        );
        assert!(!ours.device(PHONE).unwrap().is_member());

        ours.remove_machine(B, A);
        ours.merge(
            older(
                serde_json::json!([{
                    "id": B, "name": "Back", "entry": {"state": "member", "counter": 40, "by": B, "changed_unix": 1}
                }]),
                serde_json::json!([]),
            ),
            A,
        );
        assert!(
            !ours.is_member_machine(B),
            "an older machine's own refresh is no admission"
        );
        ours.merge(
            older(
                serde_json::json!([{
                    "id": B, "name": "Back", "entry": {"state": "member", "counter": 50, "by": X, "changed_unix": 1}
                }]),
                serde_json::json!([]),
            ),
            A,
        );
        assert!(
            !ours.is_member_machine(B),
            "an older member's admission that saw no removal does not cover one"
        );

        let mut fresh = GroupState::adopt(
            older(
                serde_json::json!([
                    {"id": A, "name": "Desk", "entry": {"state": "member", "counter": 1, "by": A, "changed_unix": 1}},
                    {"id": C, "name": "Old", "entry": {"state": "removed", "counter": 3, "by": A, "changed_unix": 1}}
                ]),
                serde_json::json!([]),
            ),
            B,
            A,
        );
        assert!(fresh.is_member_machine(A) && !fresh.is_member_machine(C));
        assert_eq!(fresh.machine(C).unwrap().standing.removals[A], 3);

        fresh.merge(
            older(
                serde_json::json!([
                    {"id": X, "name": "Unknown", "entry": {"state": "member", "counter": 4, "by": X, "changed_unix": 1}}
                ]),
                serde_json::json!([]),
            ),
            B,
        );
        let x = fresh.machine(X).unwrap();
        assert!(
            !x.is_member() && x.entry.is_member(),
            "an older machine's refresh of itself admits it nowhere and removes it from no older member"
        );
    }

    #[test]
    fn an_older_member_s_removal_holds_below_a_newer_row_but_an_echo_of_a_newer_one_does_not() {
        let mut ours = with_machines(&[A, B, X]);
        ours.admit_device(PHONE, "Phone", None, A, None);
        for port in 0..4 {
            let mut this = ours.machine(X).unwrap().clone();
            this.addrs = vec![format!("10.0.0.3:{port}")];
            ours.update_own(&this);
            ours.admit_device(PHONE, "Phone", None, A, None);
        }
        let mut echoed = ours.clone();
        assert!(ours.merge(
            older(
                serde_json::json!([{
                    "id": X, "name": "Machine", "entry": {"state": "removed", "counter": 3, "by": B, "changed_unix": 1}
                }]),
                serde_json::json!([{
                    "id": PHONE, "name": "Phone", "entry": {"state": "removed", "counter": 3, "by": B, "changed_unix": 1}
                }]),
            ),
            A,
        ));
        let x = ours.machine(X).unwrap();
        assert!(!x.is_member() && !ours.device(PHONE).unwrap().is_member());
        assert!(
            !x.entry.is_member() && x.entry.counter > 5,
            "older members hear the removal again above the newer row"
        );

        echoed.set_build(A, BuildVersion::only_protocol(45), false);
        echoed.merge(
            older(
                serde_json::json!([{
                    "id": X, "name": "Machine", "entry": {"state": "removed", "counter": 3, "by": A, "changed_unix": 1}
                }]),
                serde_json::json!([]),
            ),
            A,
        );
        assert!(echoed.is_member_machine(X));
    }

    #[test]
    fn a_machine_that_rejoins_through_a_stale_member_keeps_its_removals() {
        let mut origin = with_machines(&[A, B, C]);
        origin.admit_device(PHONE, "Phone", None, A, None);
        let mut on_a = origin.clone();
        let mut on_b = origin.clone();
        let mut on_c = origin;
        on_b.remove_device(PHONE, B);
        on_c.merge(on_b.clone(), C);
        on_c.admit_device(PHONE, "Phone", None, C, None);
        assert!(on_c.device(PHONE).unwrap().is_member());

        on_b.remove_machine(B, B);
        let left = LeftGroup::new(&on_b, B).unwrap();
        on_a.admit_machine(row(B), A);
        let mut rejoined = GroupState::adopt(on_a, B, A);
        rejoined.rejoin(left, B);
        assert!(rejoined.is_member_machine(B));

        rejoined.remove_device(PHONE, B);
        rejoined.merge(on_c.clone(), B);
        on_c.merge(rejoined.clone(), C);
        assert!(
            !rejoined.device(PHONE).unwrap().is_member()
                && !on_c.device(PHONE).unwrap().is_member(),
            "the second revocation is newer than the pairing that covered the first"
        );
    }

    #[test]
    fn attributes_relayed_from_an_older_machine_keep_moving_and_a_missing_hide_clears_nothing() {
        let origin = with_machines(&[A, B, C]);
        let (mut on_b, mut on_c) = (origin.clone(), origin);
        on_b.merge(
            older(
                serde_json::json!([{
                    "id": A, "name": "Machine", "accepts": {"threads": true, "projects": false},
                    "entry": {"state": "member", "counter": 5, "by": A, "changed_unix": 1}
                }]),
                serde_json::json!([]),
            ),
            B,
        );
        on_c.merge(on_b, C);
        assert_eq!(
            on_c.machine(A).unwrap().accepts,
            Some(MachineAccepts {
                threads: true,
                projects: false
            })
        );

        let mut this = on_c.machine(C).unwrap().clone();
        this.hidden = Some(Hidden::FromGroup);
        on_c.update_own(&this);
        let mut without = on_c.machine(C).unwrap().clone();
        without.hidden = None;
        without.revision += 1;
        let mut relayed = on_c.clone();
        relayed.machines.retain(|machine| machine.id == C);
        relayed.machines[0] = without;
        on_c.merge(relayed, C);
        assert_eq!(on_c.machine(C).unwrap().hidden, Some(Hidden::FromGroup));
    }

    #[test]
    fn a_promoted_link_stays_a_group_and_keeps_its_title_past_a_member_that_drops_both() {
        let mut ours = with_machines(&[A, B]);
        ours.direct = true;
        let mut theirs = ours.clone();
        ours.promoted = true;
        ours.set_title("Home".into(), A);
        ours.set_icon(B, Some("🦊".into()), A);
        assert!(theirs.is_direct());

        let mut dropped = theirs.clone();
        dropped.direct = false;
        ours.merge(dropped, A);
        assert!(theirs.merge(ours.clone(), B));
        for state in [&ours, &theirs] {
            assert!(!state.is_direct());
            assert_eq!(state.display_name(), "Home");
            assert_eq!(state.machine(B).unwrap().icon_text().as_deref(), Some("🦊"));
        }
        assert_eq!(ours, theirs);
    }

    #[test]
    fn where_a_device_came_from_converges() {
        let origin = with_machines(&[A, B]);
        let (mut on_a, mut on_b) = (origin.clone(), origin);
        on_a.admit_device(PHONE, "Phone", None, A, Some((X, true)));
        on_b.admit_device(PHONE, "Phone", None, B, Some((C, false)));
        let (mut a_then_b, mut b_then_a) = (on_a.clone(), on_b.clone());
        a_then_b.merge(on_b, A);
        b_then_a.merge(on_a, A);
        let provenance = |state: &GroupState| {
            let device = state.device(PHONE).unwrap();
            (device.brought_by.clone(), device.window)
        };
        assert_eq!(provenance(&a_then_b), provenance(&b_then_a));
    }
}

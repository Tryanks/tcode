use serde::{Deserialize, Serialize};
use tcode_client::pairing::{MAX_ADDRS, MAX_TRAVERSE, valid_host_id};
use tcode_protocol::BuildVersion;

pub const ALPN_GROUP: &[u8] = b"tcode/group/1";
pub const MAX_GROUP_LINE: usize = 512 * 1024;
pub const MAX_ROSTER_LINE: usize = 64 * 1024;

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
        }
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupState {
    pub id: String,
    pub name: String,
    pub machines: Vec<GroupMachine>,
    pub devices: Vec<GroupDevice>,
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Roster {
    pub id: String,
    pub name: String,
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoiningDevice {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GroupLine {
    Join {
        group: String,
        secret: String,
        machine: JoiningMachine,
    },
    Sync {
        state: GroupState,
    },
    Joined {
        state: GroupState,
    },
    Rejected {
        reason: GroupRejection,
    },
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

fn valid_hints(traverse: &[String], relay: Option<&str>, addrs: &[String]) -> bool {
    traverse.len() <= MAX_TRAVERSE
        && traverse.iter().all(|value| value.len() <= 512)
        && relay.is_none_or(|relay| relay.len() <= 512)
        && addrs.len() <= MAX_ADDRS
        && addrs
            .iter()
            .all(|addr| addr.parse::<std::net::SocketAddr>().is_ok())
}

impl GroupState {
    pub fn new(id: String, name: String) -> Self {
        Self {
            id,
            name,
            machines: Vec::new(),
            devices: Vec::new(),
        }
    }

    pub fn machine(&self, id: &str) -> Option<&GroupMachine> {
        self.machines.iter().find(|machine| machine.id == id)
    }

    pub fn device(&self, id: &str) -> Option<&GroupDevice> {
        self.devices.iter().find(|device| device.id == id)
    }

    pub fn is_member_machine(&self, id: &str) -> bool {
        self.machine(id)
            .is_some_and(|machine| machine.entry.is_member())
    }

    pub fn member_machines(&self) -> impl Iterator<Item = &GroupMachine> {
        self.machines
            .iter()
            .filter(|machine| machine.entry.is_member())
    }

    fn next_entry(previous: Option<&Entry>, state: Membership, by: &str) -> Entry {
        Entry {
            state,
            counter: previous.map_or(1, |entry| entry.counter + 1),
            by: by.to_owned(),
            changed_unix: crate::identity::now_unix(),
        }
    }

    pub fn set_device(
        &mut self,
        id: &str,
        name: &str,
        platform: Option<&str>,
        state: Membership,
        by: &str,
    ) {
        match self.devices.iter_mut().find(|device| device.id == id) {
            Some(device) => {
                device.entry = Self::next_entry(Some(&device.entry), state, by);
                device.name = name.to_owned();
                device.platform = platform.map(str::to_owned);
            }
            None => self.devices.push(GroupDevice {
                id: id.to_owned(),
                name: name.to_owned(),
                platform: platform.map(str::to_owned),
                entry: Self::next_entry(None, state, by),
                version: None,
            }),
        }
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
            counter: machine.build.as_ref().map_or(1, |build| build.counter + 1),
        });
        true
    }

    pub fn set_machine(&mut self, machine: GroupMachine, state: Membership, by: &str) {
        match self
            .machines
            .iter_mut()
            .find(|known| known.id == machine.id)
        {
            Some(known) => {
                let entry = Self::next_entry(Some(&known.entry), state, by);
                let label = known.label.take();
                let build = known.build.take();
                *known = GroupMachine {
                    entry,
                    label,
                    build,
                    ..machine
                };
            }
            None => self.machines.push(GroupMachine {
                entry: Self::next_entry(None, state, by),
                ..machine
            }),
        }
    }

    pub fn set_label(&mut self, id: &str, text: Option<String>, by: &str) -> bool {
        let Some(machine) = self.machines.iter_mut().find(|machine| machine.id == id) else {
            return false;
        };
        machine.label = Some(MachineLabel {
            text,
            counter: machine.label.as_ref().map_or(1, |label| label.counter + 1),
            by: by.to_owned(),
        });
        true
    }

    pub fn merge(&mut self, other: GroupState) -> bool {
        let mut changed = false;
        for mut machine in other.machines {
            match self
                .machines
                .iter()
                .position(|known| known.id == machine.id)
            {
                Some(index) => {
                    let known = &mut self.machines[index];
                    let label = machine.label.take();
                    let build = machine.build.take();
                    if machine.entry.rank() > known.entry.rank() {
                        machine.label = known.label.take();
                        machine.build = known.build.take();
                        *known = machine;
                        changed = true;
                    }
                    if let Some(build) = build
                        && known
                            .build
                            .as_ref()
                            .is_none_or(|ours| build.counter > ours.counter)
                    {
                        known.build = Some(build);
                        changed = true;
                    }
                    if let Some(label) = label
                        && known
                            .label
                            .as_ref()
                            .is_none_or(|ours| label.rank() > ours.rank())
                    {
                        known.label = Some(label);
                        changed = true;
                    }
                }
                None => {
                    self.machines.push(machine);
                    changed = true;
                }
            }
        }
        for mut device in other.devices {
            match self.devices.iter().position(|known| known.id == device.id) {
                Some(index) => {
                    let known = &mut self.devices[index];
                    let before = known.version.take();
                    let version = DeviceVersion::newer(before.clone(), device.version.take());
                    if device.entry.rank() > known.entry.rank() {
                        *known = device;
                        changed = true;
                    }
                    changed |= before != version;
                    known.version = version;
                }
                None => {
                    self.devices.push(device);
                    changed = true;
                }
            }
        }
        changed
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
            machines: self
                .machines
                .iter()
                .map(|machine| RosterMachine {
                    id: machine.id.clone(),
                    name: machine.name.clone(),
                    traverse: machine.traverse.clone(),
                    relay: machine.relay.clone(),
                    addrs: machine.addrs.clone(),
                    member: machine.entry.is_member(),
                    label: machine.label.as_ref().and_then(|label| label.text.clone()),
                    version: machine.build.as_ref().map(|build| build.version.clone()),
                    accepts_updates: machine.build.as_ref().map(|build| build.updates),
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
    const PHONE: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

    fn state() -> GroupState {
        GroupState::new("AAAAAAAAAAAAAAAAAAAAAA".into(), "Home".into())
    }

    #[test]
    fn concurrent_changes_converge_on_the_removal_and_a_later_pairing_wins() {
        let mut origin = state();
        origin.set_device(PHONE, "Phone", None, Membership::Member, A);
        let (on_a, mut on_b) = (origin.clone(), origin.clone());
        on_b.set_device(PHONE, "Phone", None, Membership::Removed, B);

        let mut a_then_b = on_a.clone();
        assert!(a_then_b.merge(on_b.clone()));
        let mut b_then_a = on_b;
        assert!(!b_then_a.merge(on_a), "the removal already outranks");
        assert_eq!(a_then_b, b_then_a);
        assert!(!a_then_b.device(PHONE).unwrap().entry.is_member());

        a_then_b.set_device(PHONE, "Phone", None, Membership::Member, A);
        assert!(b_then_a.merge(a_then_b));
        assert!(b_then_a.device(PHONE).unwrap().entry.is_member());
    }

    fn with_machines() -> GroupState {
        let mut st = state();
        for id in [A, B] {
            st.set_machine(
                GroupMachine::new(id.into(), "Machine".into(), Vec::new(), None, Vec::new()),
                Membership::Member,
                id,
            );
        }
        st
    }

    #[test]
    fn concurrent_labels_converge_and_a_later_clearing_wins() {
        let origin = with_machines();
        let (mut on_a, mut on_b) = (origin.clone(), origin);
        assert!(
            on_a.set_label(A, Some("NAS".into()), A) && on_b.set_label(A, Some("Attic".into()), B)
        );

        let (mut a_then_b, mut b_then_a) = (on_a.clone(), on_b.clone());
        a_then_b.merge(on_b);
        b_then_a.merge(on_a);
        assert_eq!(a_then_b, b_then_a);

        a_then_b.set_label(A, None, A);
        assert!(b_then_a.merge(a_then_b.clone()));
        assert_eq!(a_then_b, b_then_a);
        assert_eq!(
            b_then_a.machine(A).unwrap().label.as_ref().unwrap().text,
            None
        );
    }

    #[test]
    fn a_label_outlives_a_state_and_an_entry_that_lack_it() {
        let mut ours = with_machines();
        ours.set_label(B, Some("Laptop".into()), A);
        let older: GroupState = serde_json::from_value(serde_json::json!({
            "id": "AAAAAAAAAAAAAAAAAAAAAA",
            "name": "Home",
            "machines": [{
                "id": B, "name": "Renamed", "relay": "https://relay.example/",
                "entry": {"state": "member", "counter": 7, "by": B, "changed_unix": 1}
            }],
            "devices": []
        }))
        .unwrap();
        assert_eq!(older.machine(B).unwrap().accepts, None);

        assert!(ours.merge(older));
        let m = ours.machine(B).unwrap();
        assert_eq!(
            (
                m.name.as_str(),
                m.entry.counter,
                m.label.as_ref().unwrap().text.as_deref()
            ),
            ("Renamed", 7, Some("Laptop"))
        );

        ours.set_machine(
            GroupMachine::new(B.into(), "Laptop B".into(), Vec::new(), None, Vec::new()),
            Membership::Member,
            B,
        );
        assert_eq!(
            ours.roster()
                .machines
                .iter()
                .find(|m| m.id == B)
                .unwrap()
                .label
                .as_deref(),
            Some("Laptop")
        );
    }
}

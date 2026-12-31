use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "StoredHost")]
pub struct PairedHost {
    pub host_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_name: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub traverse: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub addrs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_connected_unix: Option<u64>,
    pub paired: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<HostGroup>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub departures: Vec<HeardRemovals>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<tcode_protocol::BuildVersion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostGroup {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub direct: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<HiddenClaim>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removals: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeardRemovals {
    pub group: String,
    pub count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HiddenClaim {
    pub hidden: tcode_protocol::Hidden,
    pub revision: u64,
}

#[derive(Deserialize)]
struct StoredHost {
    host_id: String,
    name: String,
    space_id: Option<String>,
    space_name: Option<String>,
    #[serde(default, deserialize_with = "traverse_list")]
    traverse: Vec<String>,
    relay: Option<String>,
    #[serde(default)]
    addrs: Vec<String>,
    last_connected_unix: Option<u64>,
    paired: Option<bool>,
    #[serde(default)]
    groups: Vec<HostGroup>,
    #[serde(default)]
    departures: Vec<HeardRemovals>,
    label: Option<String>,
    icon: Option<String>,
    version: Option<tcode_protocol::BuildVersion>,
    group_id: Option<String>,
    group_name: Option<String>,
    hidden: Option<HiddenClaim>,
    removals: Option<HeardRemovals>,
}

impl From<StoredHost> for PairedHost {
    fn from(stored: StoredHost) -> Self {
        let mut host = Self {
            host_id: stored.host_id,
            name: stored.name,
            space_id: stored.space_id,
            space_name: stored.space_name,
            traverse: stored.traverse,
            relay: stored.relay,
            addrs: stored.addrs,
            last_connected_unix: stored.last_connected_unix,
            paired: stored.paired.unwrap_or(true),
            groups: stored.groups,
            departures: stored.departures,
            label: stored.label,
            icon: stored.icon,
            version: stored.version,
        };
        if let Some(id) = stored.group_id {
            host.groups.push(HostGroup {
                name: stored.group_name.unwrap_or_default(),
                direct: false,
                hidden: stored.hidden,
                removals: None,
                id,
            });
        }
        if let Some(heard) = stored.removals {
            host.hear_removals(&heard.group, heard.count);
        }
        host
    }
}

impl HiddenClaim {
    pub fn hides_from_devices(&self) -> bool {
        self.hidden == tcode_protocol::Hidden::FromGroup
    }
}

impl HostGroup {
    pub fn hear_hidden(&mut self, heard: Option<HiddenClaim>) {
        if let Some(heard) = heard
            && self
                .hidden
                .is_none_or(|known| heard.revision > known.revision)
        {
            self.hidden = Some(heard);
        }
    }
}

impl PairedHost {
    pub fn named(host_id: String, name: String) -> Self {
        Self {
            host_id,
            name,
            space_id: None,
            space_name: None,
            traverse: Vec::new(),
            relay: None,
            addrs: Vec::new(),
            last_connected_unix: None,
            paired: true,
            groups: Vec::new(),
            departures: Vec::new(),
            label: None,
            icon: None,
            version: None,
        }
    }

    pub fn title(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }

    pub fn group(&self, id: &str) -> Option<&HostGroup> {
        self.groups.iter().find(|group| group.id == id)
    }

    pub fn enter_group(&mut self, heard: HostGroup) {
        let id = heard.id.clone();
        let departed = self
            .departures
            .iter()
            .position(|known| known.group == id)
            .map(|at| self.departures.remove(at).count);
        let count = heard.removals.max(departed);
        match self.groups.iter_mut().find(|group| group.id == id) {
            Some(group) => {
                group.name = heard.name;
                group.direct = heard.direct;
                group.hear_hidden(heard.hidden);
            }
            None => self.groups.push(heard),
        }
        if let Some(count) = count {
            self.hear_removals(&id, count);
        }
    }

    pub fn leave_group(&mut self, id: &str) {
        let Some(at) = self.groups.iter().position(|group| group.id == id) else {
            return;
        };
        if let Some(count) = self.groups.remove(at).removals {
            self.hear_removals(id, count);
        }
        if self.groups.is_empty() {
            self.label = None;
            self.icon = None;
        }
    }

    pub fn is_known_only_as_removed(&self) -> bool {
        !self.paired && self.groups.is_empty()
    }

    pub fn hear_removals(&mut self, group: &str, count: u64) {
        if let Some(member) = self.groups.iter_mut().find(|member| member.id == group) {
            member.removals = member.removals.max(Some(count));
        } else if let Some(known) = self
            .departures
            .iter_mut()
            .find(|known| known.group == group)
        {
            known.count = known.count.max(count);
        } else {
            self.departures.push(HeardRemovals {
                group: group.to_owned(),
                count,
            });
        }
    }

    pub fn missed_removal(&self, group: &str, count: u64) -> bool {
        let departed = self.departures.iter().find(|known| known.group == group);
        self.group(group)
            .and_then(|member| member.removals)
            .max(departed.map(|known| known.count))
            .is_some_and(|known| known > count)
    }
}

fn traverse_list<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        List(Vec<String>),
        One(Option<String>),
    }
    Ok(match Stored::deserialize(deserializer)? {
        Stored::List(list) => list,
        Stored::One(one) => one.into_iter().collect(),
    })
}

pub const MAX_ADDRS: usize = 16;
pub const TRAVERSE_OFFICIAL: &str = "official";
pub const TRAVERSE_OFF: &str = "off";
pub const MAX_TRAVERSE: usize = 8;
pub const MAX_LINK_LEN: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairError {
    Invalid,
    Disabled,
    Busy,
    AlreadyMember,
    SpaceUnavailable,
    Unreachable(String),
    Lost(String),
    Protocol(String),
    Device(String),
    Unsupported,
}

impl std::fmt::Display for PairError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid => f.write_str("invalid or expired invitation"),
            Self::Disabled => f.write_str("pairing_disabled"),
            Self::AlreadyMember => f.write_str("already_member"),
            Self::SpaceUnavailable => f.write_str("space_unavailable"),
            Self::Busy => f.write_str("the machine could not record the pairing; try again"),
            Self::Unreachable(error) => write!(f, "could not connect to the machine: {error}"),
            Self::Lost(error) => write!(f, "lost the connection to the machine: {error}"),
            Self::Protocol(error) => write!(f, "invalid pairing response: {error}"),
            Self::Device(error) => f.write_str(error),
            Self::Unsupported => f.write_str("this client cannot add machines"),
        }
    }
}

impl std::error::Error for PairError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum HostsChange {
    Remember { host: Box<PairedHost> },
    Remove { host_id: String },
    Connected { host_id: String, unix: u64 },
}

impl HostsChange {
    pub fn apply(self, hosts: &mut Vec<PairedHost>) {
        match self {
            Self::Remember { host } => remember_host(hosts, *host),
            Self::Remove { host_id } => hosts.retain(|host| host.host_id != host_id),
            Self::Connected { host_id, unix } => {
                if let Some(host) = hosts.iter_mut().find(|host| host.host_id == host_id) {
                    host.last_connected_unix = Some(unix);
                }
            }
        }
    }
}

pub fn remember_host(hosts: &mut Vec<PairedHost>, mut host: PairedHost) {
    let known = hosts
        .iter()
        .position(|known| known.host_id == host.host_id)
        .map(|at| hosts.remove(at));
    if let Some(known) = known
        && known.space_id.is_none()
        && host.space_id.is_none()
    {
        let joined = std::mem::replace(&mut host.groups, known.groups);
        host.departures = known.departures;
        for group in joined {
            if host.group(&group.id).is_none() {
                host.enter_group(group);
            }
        }
        host.paired |= known.paired;
        host.label = host.label.or(known.label);
        host.icon = host.icon.or(known.icon);
        host.version = host.version.or(known.version);
    }
    hosts.push(host);
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairInvite {
    pub host_id: String,
    pub secret: String,
    pub space: Option<String>,
    pub group: Option<String>,
    pub peer: bool,
    pub traverse: Vec<String>,
    pub relay: Option<String>,
    pub port: u16,
}

impl PairInvite {
    pub fn paired(&self, host_name: String) -> PairedHost {
        PairedHost {
            space_id: self.space.clone(),
            traverse: self.traverse.clone(),
            relay: self.relay.clone(),
            ..PairedHost::named(self.host_id.clone(), host_name)
        }
    }
}

pub fn valid_host_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub const SECRET_BYTES: usize = 16;
pub const SECRET_LEN: usize = 22;

pub fn encode_secret(bytes: &[u8; SECRET_BYTES]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn valid_invitation_secret(secret: &str) -> bool {
    secret.len() == SECRET_LEN
        && URL_SAFE_NO_PAD
            .decode(secret)
            .is_ok_and(|bytes| bytes.len() == SECRET_BYTES)
}

pub fn valid_space_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && !id.chars().any(char::is_control)
}

fn valid_url(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some_and(|host| !host.is_empty())
    })
}

fn parse_port(value: &str) -> Option<u16> {
    let port: u16 = value.parse().ok()?;
    (port != 0 && port.to_string() == value).then_some(port)
}

pub fn parse_pair_url(value: &str) -> Option<PairInvite> {
    let value = value.trim();
    if value.len() > MAX_LINK_LEN {
        return None;
    }
    let url = Url::parse(value).ok()?;
    if url.scheme() != "tcode" || url.host_str() != Some("pair") {
        return None;
    }
    let pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let all = |name: &'static str| {
        pairs
            .iter()
            .filter(move |(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    let field = |name: &'static str| -> Result<Option<String>, ()> {
        let mut values = all(name);
        let first = values.next().map(str::to_owned);
        match values.next() {
            Some(_) => Err(()),
            None => Ok(first),
        }
    };
    if field("v").ok()?? != "3" {
        return None;
    }
    let host_id = field("id").ok()??;
    if !valid_host_id(&host_id) {
        return None;
    }
    let secret = field("secret").ok()??;
    if !valid_invitation_secret(&secret) {
        return None;
    }
    let space = field("space").ok()?;
    if space.as_deref().is_some_and(|id| !valid_space_id(id)) {
        return None;
    }
    let group = field("group").ok()?;
    if group
        .as_deref()
        .is_some_and(|id| space.is_some() || !valid_invitation_secret(id))
    {
        return None;
    }
    let peer = match field("peer").ok()?.as_deref() {
        None => false,
        Some("1") if space.is_none() && group.is_none() => true,
        Some(_) => return None,
    };
    let entries: Vec<&str> = all("traverse").collect();
    let off_alone = entries == [TRAVERSE_OFF];
    if entries.len() > MAX_TRAVERSE
        || entries.iter().any(|value| {
            !(*value == TRAVERSE_OFFICIAL
                || valid_url(value)
                || (*value == TRAVERSE_OFF && off_alone))
        })
    {
        return None;
    }
    let mut traverse: Vec<String> = Vec::new();
    for value in entries {
        if !traverse.iter().any(|known| known == value) {
            traverse.push(value.to_owned());
        }
    }
    let relay = field("relay").ok()?;
    if relay.as_deref().is_some_and(|url| !valid_url(url)) {
        return None;
    }
    let port = parse_port(&field("port").ok()??)?;
    Some(PairInvite {
        host_id,
        secret,
        space,
        group,
        peer,
        traverse,
        relay,
        port,
    })
}

pub fn pair_url(invite: &PairInvite) -> String {
    let mut url = Url::parse("tcode://pair").expect("static pairing URL is valid");
    let mut query = url.query_pairs_mut();
    query
        .append_pair("v", "3")
        .append_pair("id", &invite.host_id)
        .append_pair("secret", &invite.secret);
    if let Some(space) = &invite.space {
        query.append_pair("space", space);
    }
    if let Some(group) = &invite.group {
        query.append_pair("group", group);
    }
    if invite.peer {
        query.append_pair("peer", "1");
    }
    for traverse in invite.traverse.iter().take(MAX_TRAVERSE) {
        query.append_pair("traverse", traverse);
    }
    if let Some(relay) = &invite.relay {
        query.append_pair("relay", relay);
    }
    query.append_pair("port", &invite.port.to_string());
    drop(query);
    url.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "a5f3c6ea6ba6c5c5d0c4e2b7a5f3c6ea6ba6c5c5d0c4e2b7a5f3c6ea6ba6c5c5";

    #[test]
    fn pairing_again_replaces_the_saved_host_instead_of_duplicating_it() {
        let host = |id: &str, name: &str| PairedHost {
            host_id: id.into(),
            name: name.into(),
            space_id: None,
            space_name: None,
            traverse: Vec::new(),
            relay: None,
            addrs: vec!["192.168.1.2:47420".into()],
            last_connected_unix: None,
            paired: true,
            groups: Vec::new(),
            departures: Vec::new(),
            label: None,
            icon: None,
            version: None,
        };
        let mut hosts = vec![host("desk", "first"), host("laptop", "laptop")];
        remember_host(&mut hosts, host("desk", "second"));
        assert_eq!(
            hosts,
            vec![host("laptop", "laptop"), host("desk", "second")]
        );
    }

    #[test]
    fn a_saved_host_without_traverse_keeps_its_connection_hints() {
        let host: PairedHost = serde_json::from_str(&format!(
            r#"{{"host_id":"{ID}","name":"Desk","relay":"https://euw1-1.relay.iroh.network./","addrs":["192.168.1.2:47420"],"last_connected_unix":42}}"#
        ))
        .unwrap();
        assert!(host.traverse.is_empty());
        assert_eq!(
            host.relay.as_deref(),
            Some("https://euw1-1.relay.iroh.network./")
        );
        assert_eq!(host.addrs, ["192.168.1.2:47420"]);
        assert_eq!(host.last_connected_unix, Some(42));
    }

    #[test]
    fn saved_hosts_from_the_single_traverse_value_load_as_the_list() {
        let load = |traverse: &str| -> PairedHost {
            serde_json::from_str(&format!(
                r#"{{"host_id":"{ID}","name":"Desk","traverse":{traverse}}}"#
            ))
            .unwrap()
        };
        assert!(load("null").traverse.is_empty());
        assert_eq!(load(r#""off""#).traverse, [TRAVERSE_OFF]);
        let custom = load(r#""https://traverse.example/""#);
        assert_eq!(custom.traverse, ["https://traverse.example/"]);
        assert_eq!(
            serde_json::to_value(&custom).unwrap()["traverse"],
            serde_json::json!(["https://traverse.example/"])
        );
        assert_eq!(
            load(r#"["official","https://traverse.example/"]"#).traverse,
            [TRAVERSE_OFFICIAL, "https://traverse.example/"]
        );
    }

    #[test]
    fn a_saved_host_from_the_single_group_fields_keeps_its_membership_and_heard_removals() {
        let load = |fields: serde_json::Value| -> PairedHost {
            let mut stored = serde_json::json!({"host_id": ID, "name": "Desk"});
            stored
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            serde_json::from_value(stored).unwrap()
        };
        let member = load(serde_json::json!({
            "group_id": "home", "group_name": "Home",
            "hidden": {"hidden": "from_group", "revision": 3},
            "removals": {"group": "home", "count": 2}
        }));
        let home = HostGroup {
            id: "home".into(),
            name: "Home".into(),
            direct: false,
            hidden: Some(HiddenClaim {
                hidden: tcode_protocol::Hidden::FromGroup,
                revision: 3,
            }),
            removals: Some(2),
        };
        assert_eq!(member.groups, [home]);
        assert_eq!(
            serde_json::from_str::<PairedHost>(&serde_json::to_string(&member).unwrap()).unwrap(),
            member
        );

        let removed = load(serde_json::json!({"removals": {"group": "home", "count": 2}}));
        assert!(removed.groups.is_empty());
        assert!(removed.missed_removal("home", 1));
        assert!(!removed.missed_removal("home", 2));
    }

    const SECRET: &str = "AAECAwQFBgcICQoLDA0ODw";

    #[test]
    fn invitations_round_trip_and_reject_malformed_fields() {
        let official = format!(
            "tcode://pair?v=3&id={ID}&secret={SECRET}&relay=https%3A%2F%2Fuse1-1.relay.n0.iroh.link.%2F&port=47420"
        );
        let invite = parse_pair_url(&official).unwrap();
        assert_eq!(
            invite,
            PairInvite {
                host_id: ID.into(),
                secret: encode_secret(&std::array::from_fn(|i| i as u8)),
                space: None,
                group: None,
                peer: false,
                traverse: Vec::new(),
                relay: Some("https://use1-1.relay.n0.iroh.link./".into()),
                port: 47420,
            }
        );
        assert_eq!(pair_url(&invite), official);

        let wire = format!(
            "tcode://pair?v=3&id={ID}&secret={SECRET}&space=shared&traverse=official&traverse=https%3A%2F%2Ftraverse.example%2F&relay=https%3A%2F%2Frelay.example%2F&port=5000"
        );
        let invite = parse_pair_url(&wire).unwrap();
        assert_eq!(
            invite,
            PairInvite {
                host_id: ID.into(),
                secret: SECRET.into(),
                space: Some("shared".into()),
                group: None,
                peer: false,
                traverse: vec![TRAVERSE_OFFICIAL.into(), "https://traverse.example/".into()],
                relay: Some("https://relay.example/".into()),
                port: 5000,
            }
        );
        assert_eq!(pair_url(&invite), wire);
        assert_eq!(
            parse_pair_url(&format!(
                "tcode://pair?port=5000&relay=https%3A%2F%2Frelay.example%2F&traverse=official&space=shared&secret={SECRET}&traverse=https%3A%2F%2Ftraverse.example%2F&id={ID}&v=3"
            )),
            Some(invite)
        );

        let lan_only = format!("tcode://pair?v=3&id={ID}&secret={SECRET}&traverse=off&port=47420");
        let off = parse_pair_url(&lan_only).unwrap();
        assert_eq!(off.traverse, [TRAVERSE_OFF]);
        assert_eq!(off.relay, None);
        assert_eq!(pair_url(&off), lan_only);

        let group_link = format!(
            "tcode://pair?v=3&id={ID}&secret={SECRET}&group={SECRET}&traverse=off&port=47420"
        );
        let group = parse_pair_url(&group_link).unwrap();
        assert_eq!(group.group.as_deref(), Some(SECRET));
        assert_eq!(pair_url(&group), group_link);
        assert!(parse_pair_url(&group_link.replace("&group=", "&space=shared&group=")).is_none());
        assert!(
            parse_pair_url(&group_link.replace(&format!("group={SECRET}"), "group=home")).is_none()
        );

        let direct_link =
            format!("tcode://pair?v=3&id={ID}&secret={SECRET}&peer=1&traverse=off&port=47420");
        let direct = parse_pair_url(&direct_link).unwrap();
        assert!(direct.peer);
        assert_eq!(pair_url(&direct), direct_link);
        for refused in ["peer=0", "peer=1&space=shared", "peer=1&peer=1"] {
            assert!(parse_pair_url(&direct_link.replace("peer=1", refused)).is_none());
        }

        let url_safe_secret = "__-_AAAAAAAAAAAAAAAAAA";
        assert_eq!(
            parse_pair_url(&wire.replace(SECRET, url_safe_secret))
                .unwrap()
                .secret,
            url_safe_secret
        );
        for bad in [
            "",
            "123456",
            "AAECAwQFBgcICQoLDA0OD",
            "AAECAwQFBgcICQoLDA0ODw%3D%3D",
            "AAECAwQFBgcICQoLDA0ODx",
            "AAECAwQFBgcICQoLDA0OD%2B",
            "AAECAwQFBgcICQoLDA0ODwAA",
        ] {
            assert!(
                parse_pair_url(&wire.replace(SECRET, bad)).is_none(),
                "{bad:?}"
            );
        }
        for (field, replacement) in [
            ("v=3", "v=4"),
            ("v=3&", ""),
            ("tcode://", "https://"),
            ("tcode://pair", "tcode://join"),
            (&format!("secret={SECRET}"), "code=123456"),
            (&format!("id={ID}"), "id=desk"),
            (&format!("id={ID}&"), ""),
            ("port=5000", "port=0"),
            ("port=5000", "port=65536"),
            ("port=5000", "port=05000"),
            ("port=5000", "port=%2B5000"),
            ("port=5000", "port=desk"),
            ("&port=5000", ""),
            (
                "relay=https%3A%2F%2Frelay.example%2F",
                "relay=ftp%3A%2F%2Frelay",
            ),
            (
                "traverse=https%3A%2F%2Ftraverse.example%2F",
                "traverse=disabled",
            ),
            (
                "traverse=https%3A%2F%2Ftraverse.example%2F",
                "traverse=file%3A%2F%2F%2Ftmp%2Frelays.json",
            ),
            ("traverse=official", "traverse=off"),
            ("port=5000", "port=5000&port=5000"),
        ] {
            assert!(
                parse_pair_url(&wire.replace(field, replacement)).is_none(),
                "{field} -> {replacement}"
            );
        }
        let traverse_entries = |count: usize| {
            let entries: String = (0..count)
                .map(|n| format!("&traverse=https%3A%2F%2Ft{n}.example%2F"))
                .collect();
            format!("tcode://pair?v=3&id={ID}&secret={SECRET}{entries}&port=1")
        };
        assert_eq!(
            parse_pair_url(&traverse_entries(MAX_TRAVERSE))
                .unwrap()
                .traverse
                .len(),
            MAX_TRAVERSE
        );
        assert!(parse_pair_url(&traverse_entries(MAX_TRAVERSE + 1)).is_none());
        let at_limit = format!(
            "{official}&padding={}",
            "x".repeat(MAX_LINK_LEN - official.len() - "&padding=".len())
        );
        assert!(parse_pair_url(&at_limit).is_some());
        assert!(parse_pair_url(&format!("{at_limit}x")).is_none());
        for space in ["".to_owned(), "s".repeat(65), "%00".into(), "%0A".into()] {
            assert!(
                parse_pair_url(&wire.replace("space=shared", &format!("space={space}"))).is_none()
            );
        }
    }
}

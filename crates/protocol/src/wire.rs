use serde::Serialize;

use crate::{Command, CommandResponse, EventEnvelope, Query, QueryResponse, Topic};

pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

pub(crate) fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

macro_rules! wire_types {
    () => {};
    ($(#[$m:meta])* $v:vis struct $n:ident { $($b:tt)* } $($r:tt)*) => {
        crate::wire::wire_types!(@flags struct [$(#[$m])*] $v $n [] [eq] [serde] [] () { $($b)* });
        crate::wire::wire_types!($($r)*);
    };
    ($(#[$m:meta])* $v:vis struct $n:ident $(@$f:ident)+ { $($b:tt)* } $($r:tt)*) => {
        crate::wire::wire_types!(@flags struct [$(#[$m])*] $v $n [] [eq] [serde] [] ($($f)+) { $($b)* });
        crate::wire::wire_types!($($r)*);
    };
    ($(#[$m:meta])* $v:vis struct $n:ident ($($in:tt)*) $(@$f:ident)* ; $($r:tt)*) => {
        crate::wire::wire_types!(@flags tuple [$(#[$m])*] $v $n [] [eq] [serde] [] ($($f)*) ($($in)*));
        crate::wire::wire_types!($($r)*);
    };
    ($(#[$m:meta])* $v:vis enum $n:ident { $($b:tt)* } $($r:tt)*) => {
        crate::wire::wire_types!(@flags enum [$(#[$m])*] $v $n [] [eq] [serde] [] () { $($b)* });
        crate::wire::wire_types!($($r)*);
    };
    ($(#[$m:meta])* $v:vis enum $n:ident $(@$f:ident)+ { $($b:tt)* } $($r:tt)*) => {
        crate::wire::wire_types!(@flags enum [$(#[$m])*] $v $n [] [eq] [serde] [] ($($f)+) { $($b)* });
        crate::wire::wire_types!($($r)*);
    };

    (@flags $k:ident $m:tt $v:vis $n:ident [$($d:ident,)*] $eq:tt $sd:tt $cat:tt (copy $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n [$($d,)* Copy,] $eq $sd $cat ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident [$($d:ident,)*] $eq:tt $sd:tt $cat:tt (default $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n [$($d,)* Default,] $eq $sd $cat ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident [$($d:ident,)*] $eq:tt $sd:tt $cat:tt (hash $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n [$($d,)* Hash,] $eq $sd $cat ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident $d:tt $eq:tt $sd:tt $cat:tt (part $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n $d [] $sd $cat ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident $d:tt $eq:tt $sd:tt $cat:tt (plain $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n $d $eq [] $cat ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident $d:tt $eq:tt $sd:tt [] (tagged $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n $d $eq $sd [#[serde(tag = "type", content = "content", rename_all = "snake_case")]] ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident $d:tt $eq:tt $sd:tt [] (snake $($f:ident)*) $b:tt) => {
        crate::wire::wire_types!(@flags $k $m $v $n $d $eq $sd [#[serde(rename_all = "snake_case")]] ($($f)*) $b);
    };

    (@flags $k:ident $m:tt $v:vis $n:ident $d:tt [eq] $sd:tt $cat:tt () $b:tt) => {
        crate::wire::wire_types!(@flags2 $k $m $v $n $d [Eq] $sd $cat $b);
    };
    (@flags $k:ident $m:tt $v:vis $n:ident $d:tt [] $sd:tt $cat:tt () $b:tt) => {
        crate::wire::wire_types!(@flags2 $k $m $v $n $d [] $sd $cat $b);
    };
    (@flags2 $k:ident $m:tt $v:vis $n:ident [$($d:ident,)*] [$($eq:ident)?] [serde] $cat:tt $b:tt) => {
        crate::wire::wire_types!(@start $k $m [#[derive(Debug, Clone, PartialEq, $($eq,)? $($d,)* serde::Serialize, serde::Deserialize)]] $cat $v $n $b);
    };
    (@flags2 $k:ident $m:tt $v:vis $n:ident [$($d:ident,)*] [$($eq:ident)?] [] $cat:tt $b:tt) => {
        crate::wire::wire_types!(@start $k $m [#[derive(Debug, Clone, PartialEq, $($eq,)? $($d,)*)]] $cat $v $n $b);
    };

    (@start struct $m:tt $der:tt $cat:tt $v:vis $n:ident { $($b:tt)* }) => {
        crate::wire::wire_types!(@fields $m $der $cat $v $n [] $($b)*);
    };
    (@start tuple [$(#[$m:meta])*] [$(#[$der:meta])*] [$(#[$cat:meta])*] $v:vis $n:ident ($($in:tt)*)) => {
        $(#[$m])* $(#[$der])* $(#[$cat])* $v struct $n($($in)*);
    };
    (@start enum $m:tt $der:tt $cat:tt $v:vis $n:ident { $($b:tt)* }) => {
        crate::wire::wire_types!(@vars $m $der $cat $v $n [] $($b)*);
    };

    (@fields [$(#[$m:meta])*] [$(#[$der:meta])*] [$(#[$cat:meta])*] $v:vis $n:ident [$($acc:tt)*]) => {
        $(#[$m])* $(#[$der])* $(#[$cat])* $v struct $n { $($acc)* }
    };
    (@fields $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* ? $fv:vis $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@fields $m $der $cat $v $n [
            $($acc)* $(#[$fm])* #[serde(default, skip_serializing_if = "Option::is_none")] $fv $fn: Option<$ft>,
        ] $($($r)*)?);
    };
    (@fields $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* * $fv:vis $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@fields $m $der $cat $v $n [
            $($acc)* $(#[$fm])* #[serde(default, skip_serializing_if = "Vec::is_empty")] $fv $fn: Vec<$ft>,
        ] $($($r)*)?);
    };
    (@fields $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* ! $fv:vis $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@fields $m $der $cat $v $n [
            $($acc)* $(#[$fm])* #[serde(default, skip_serializing_if = "std::ops::Not::not")] $fv $fn: $ft,
        ] $($($r)*)?);
    };
    (@fields $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* ~ $fv:vis $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@fields $m $der $cat $v $n [
            $($acc)* $(#[$fm])* #[serde(default, skip_serializing_if = "crate::wire::is_default")] $fv $fn: $ft,
        ] $($($r)*)?);
    };
    (@fields $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* $fv:vis $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@fields $m $der $cat $v $n [
            $($acc)* $(#[$fm])* $fv $fn: $ft,
        ] $($($r)*)?);
    };

    (@vars [$(#[$m:meta])*] [$(#[$der:meta])*] [$(#[$cat:meta])*] $v:vis $n:ident [$($acc:tt)*]) => {
        $(#[$m])* $(#[$der])* $(#[$cat])* $v enum $n { $($acc)* }
    };
    (@vars $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$vm:meta])* $vn:ident { $($vf:tt)* } $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@vfields $m $der $cat $v $n [$($acc)*] [$(#[$vm])*] $vn [] ($($($r)*)?) $($vf)*);
    };
    (@vars $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$vm:meta])* $vn:ident ( $($vt:tt)* ) $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@vars $m $der $cat $v $n [$($acc)* $(#[$vm])* $vn ( $($vt)* ),] $($($r)*)?);
    };
    (@vars $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] $(#[$vm:meta])* $vn:ident $(, $($r:tt)*)?) => {
        crate::wire::wire_types!(@vars $m $der $cat $v $n [$($acc)* $(#[$vm])* $vn,] $($($r)*)?);
    };

    (@vfields $m:tt $der:tt $cat:tt $v:vis $n:ident [$($acc:tt)*] [$(#[$vm:meta])*] $vn:ident [$($fa:tt)*] ($($r:tt)*)) => {
        crate::wire::wire_types!(@vars $m $der $cat $v $n [$($acc)* $(#[$vm])* $vn { $($fa)* },] $($r)*);
    };
    (@vfields $m:tt $der:tt $cat:tt $v:vis $n:ident $acc:tt $vm:tt $vn:ident [$($fa:tt)*] $r:tt $(#[$fm:meta])* ? $fn:ident : $ft:ty $(, $($vf:tt)*)?) => {
        crate::wire::wire_types!(@vfields $m $der $cat $v $n $acc $vm $vn [
            $($fa)* $(#[$fm])* #[serde(default, skip_serializing_if = "Option::is_none")] $fn: Option<$ft>,
        ] $r $($($vf)*)?);
    };
    (@vfields $m:tt $der:tt $cat:tt $v:vis $n:ident $acc:tt $vm:tt $vn:ident [$($fa:tt)*] $r:tt $(#[$fm:meta])* * $fn:ident : $ft:ty $(, $($vf:tt)*)?) => {
        crate::wire::wire_types!(@vfields $m $der $cat $v $n $acc $vm $vn [
            $($fa)* $(#[$fm])* #[serde(default, skip_serializing_if = "Vec::is_empty")] $fn: Vec<$ft>,
        ] $r $($($vf)*)?);
    };
    (@vfields $m:tt $der:tt $cat:tt $v:vis $n:ident $acc:tt $vm:tt $vn:ident [$($fa:tt)*] $r:tt $(#[$fm:meta])* ! $fn:ident : $ft:ty $(, $($vf:tt)*)?) => {
        crate::wire::wire_types!(@vfields $m $der $cat $v $n $acc $vm $vn [
            $($fa)* $(#[$fm])* #[serde(default, skip_serializing_if = "std::ops::Not::not")] $fn: $ft,
        ] $r $($($vf)*)?);
    };
    (@vfields $m:tt $der:tt $cat:tt $v:vis $n:ident $acc:tt $vm:tt $vn:ident [$($fa:tt)*] $r:tt $(#[$fm:meta])* ~ $fn:ident : $ft:ty $(, $($vf:tt)*)?) => {
        crate::wire::wire_types!(@vfields $m $der $cat $v $n $acc $vm $vn [
            $($fa)* $(#[$fm])* #[serde(default, skip_serializing_if = "crate::wire::is_default")] $fn: $ft,
        ] $r $($($vf)*)?);
    };
    (@vfields $m:tt $der:tt $cat:tt $v:vis $n:ident $acc:tt $vm:tt $vn:ident [$($fa:tt)*] $r:tt $(#[$fm:meta])* $fn:ident : $ft:ty $(, $($vf:tt)*)?) => {
        crate::wire::wire_types!(@vfields $m $der $cat $v $n $acc $vm $vn [
            $($fa)* $(#[$fm])* $fn: $ft,
        ] $r $($($vf)*)?);
    };
}
pub(crate) use wire_types;

wire_types! {
    pub struct ProtocolError { pub code: String, pub message: String }
    pub struct ClientMessage @part { pub id: u64, ? pub key: String, pub payload: ClientPayload, ? pub principal: Principal, ? pub group: String, ? pub reach: Vec<String> }
    pub enum Principal @tagged {
        Full,
        Space { policy_revision: u64, space_id: String, space_name: String, project_ids: Vec<String>, device_id: String, device_name: String, policy: crate::SpacePolicy },
        Machine { machine_id: String, machine_name: String },
        Viewer { device_id: String, device_name: String },
    }
    #[allow(clippy::large_enum_variant)] // Boxing would complicate the public contract.
    pub enum ClientPayload @tagged @part { Command(Command), Query(Query), Subscribe(Subscription), Unsubscribe(Subscription) }
    #[allow(clippy::large_enum_variant)] // Wire messages favor a direct typed API.
    pub enum HostMessage @tagged @part {
        Ack { id: u64, result: Result<CommandResponse, ProtocolError> },
        QueryResult { id: u64, result: Result<QueryResponse, ProtocolError> },
        Event(EventEnvelope),
        Resubscribe,
    }
    pub struct Subscription { ? pub known_index: String, pub topic: Topic, pub after: Option<u64> }
}

impl ProtocolError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn out_of_scope(message: impl Into<String>) -> Self {
        Self::new("out_of_scope", message)
    }

    pub fn decode(message: impl Into<String>) -> Self {
        Self::new("decode_error", message)
    }

    pub const UNSUPPORTED: &str = "unsupported";
    pub const UNREADABLE_REPLY: &str = "unreadable_reply";
    pub const PARTLY_UNREADABLE: &str = "partly_unreadable";
    pub const UNKNOWN_SESSION: &str = "unknown_session";
    pub const EVENT_TOO_LARGE: &str = "event_too_large";
    pub const REPLIES_WAITING: &str = "replies_waiting";

    pub fn is_from_a_version_gap(&self) -> bool {
        self.code == Self::UNSUPPORTED || self.code == Self::UNREADABLE_REPLY
    }
}

impl Subscription {
    pub fn new(topic: Topic) -> Self {
        Self {
            known_index: None,
            topic,
            after: None,
        }
    }
}

pub fn encode_line<T: Serialize>(value: &T) -> Result<String, ProtocolError> {
    serde_json::to_string(value)
        .map(|mut line| {
            line.push('\n');
            line
        })
        .map_err(|error| ProtocolError::new("encode_error", error.to_string()))
}

pub fn decode_client_line(line: &str) -> Result<ClientMessage, Box<HostMessage>> {
    let line = line.trim_end();
    serde_json::from_str(line).map_err(|error| {
        let value = serde_json::from_str::<serde_json::Value>(line).unwrap_or_default();
        let id = value["id"].as_u64();
        let refusal = match id {
            Some(_) => ProtocolError::new(
                ProtocolError::UNSUPPORTED,
                format!("this machine's version does not know that request: {error}"),
            ),
            None => ProtocolError::decode(error.to_string()),
        };
        Box::new(match (id, value["payload"]["type"].as_str()) {
            (Some(id), Some("query")) => HostMessage::QueryResult {
                id,
                result: Err(refusal),
            },
            _ => HostMessage::Ack {
                id: id.unwrap_or(0),
                result: Err(refusal),
            },
        })
    })
}

pub fn decode_host_line(line: &str) -> Result<HostMessage, ProtocolError> {
    read_host_line(line).map(|(message, _)| message)
}

pub fn read_host_line(line: &str) -> Result<(HostMessage, Vec<String>), ProtocolError> {
    let line = line.trim_end();
    let error = match serde_json::from_str(line) {
        Ok(message) => return Ok((message, Vec::new())),
        Err(error) => error,
    };
    let value = serde_json::from_str::<serde_json::Value>(line)
        .map_err(|_| ProtocolError::decode(error.to_string()))?;
    if let Some(read) = read_what_it_can(value.clone()) {
        return Ok(read);
    }
    let unreadable = || {
        ProtocolError::new(
            ProtocolError::UNREADABLE_REPLY,
            format!("this version cannot read what the machine sent: {error}"),
        )
    };
    let content = &value["content"];
    match (value["type"].as_str(), content["id"].as_u64()) {
        (Some("ack"), Some(id)) => Ok(HostMessage::Ack {
            id,
            result: Err(unreadable()),
        }),
        (Some("query_result"), Some(id)) => Ok(HostMessage::QueryResult {
            id,
            result: Err(unreadable()),
        }),
        (Some("event"), _) => serde_json::from_value::<Topic>(content["topic"].clone())
            .map(|topic| {
                HostMessage::Event(EventEnvelope {
                    request_id: content["request_id"].as_u64(),
                    topic,
                    event: crate::ServerEvent::Unreadable(unreadable()),
                })
            })
            .map_err(|_| ProtocolError::decode(error.to_string())),
        _ => Err(ProtocolError::decode(error.to_string())),
    }
    .map(|message| (message, Vec::new()))
}

const PAYLOAD: [&str; 2] = ["content", "event"];
const MOST_SET_ASIDE: usize = 64;

fn read_what_it_can(mut value: serde_json::Value) -> Option<(HostMessage, Vec<String>)> {
    if value["type"] != "event" {
        return None;
    }
    let mut set_aside = Vec::new();
    while set_aside.len() < MOST_SET_ASIDE {
        let error = match serde_path_to_error::deserialize::<_, HostMessage>(&value) {
            Ok(message) => return Some((message, set_aside)),
            Err(error) => error,
        };
        let mut steps = Vec::new();
        let mut node = &value;
        for segment in error.path().iter() {
            let step = match segment {
                serde_path_to_error::Segment::Seq { index } => Step::Index(*index),
                serde_path_to_error::Segment::Map { key } => Step::Key(key.clone()),
                serde_path_to_error::Segment::Enum { variant } => Step::Key(variant.clone()),
                serde_path_to_error::Segment::Unknown => break,
            };
            let next = match &step {
                Step::Index(index) => node.get(index),
                Step::Key(key) => node.get(key),
            };
            match (next, segment) {
                (Some(next), _) => {
                    node = next;
                    steps.push(step);
                }
                (None, serde_path_to_error::Segment::Enum { .. }) => {}
                (None, _) => break,
            }
        }
        let inside_payload = steps.len() > PAYLOAD.len() + 1
            && steps
                .iter()
                .zip(PAYLOAD)
                .all(|(step, key)| matches!(step, Step::Key(found) if found == key));
        if !inside_payload {
            return None;
        }
        let last = steps.pop()?;
        let mut parent = &mut value;
        for step in &steps {
            parent = match step {
                Step::Index(index) => parent.get_mut(index)?,
                Step::Key(key) => parent.get_mut(key)?,
            };
        }
        match (&last, parent) {
            (Step::Index(index), serde_json::Value::Array(items)) if *index < items.len() => {
                items.remove(*index);
            }
            (Step::Key(key), serde_json::Value::Object(fields)) => {
                fields.shift_remove(key)?;
            }
            _ => return None,
        }
        steps.push(last);
        let path = steps[PAYLOAD.len()..]
            .iter()
            .map(|step| match step {
                Step::Index(index) => index.to_string(),
                Step::Key(key) => key.clone(),
            })
            .collect::<Vec<_>>()
            .join(".");
        let inside = format!("{path}.");
        set_aside.retain(|earlier: &String| !earlier.starts_with(&inside));
        set_aside.push(path);
    }
    None
}

enum Step {
    Index(usize),
    Key(String),
}

pub(crate) fn record<'de, D>(deserializer: D) -> Result<tcode_core::session::StoredEvent, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(read_record(serde::Deserialize::deserialize(deserializer)?))
}

pub(crate) fn records<'de, D>(
    deserializer: D,
) -> Result<Vec<tcode_core::session::StoredEvent>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let rows: Vec<serde_json::Value> = serde::Deserialize::deserialize(deserializer)?;
    Ok(rows.into_iter().map(read_record).collect())
}

fn read_record(row: serde_json::Value) -> tcode_core::session::StoredEvent {
    match serde::Deserialize::deserialize(&row) {
        Ok(record) => record,
        Err(_) => tcode_core::session::StoredEvent::unreadable(&row.to_string()),
    }
}

pub(crate) mod base64_bytes {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer, de::Error as _};

    pub fn serialize<S>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        STANDARD.decode(&value).map_err(D::Error::custom)
    }
}

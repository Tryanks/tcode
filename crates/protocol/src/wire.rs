use serde::{Serialize, de::DeserializeOwned};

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
    pub struct ClientMessage @part { pub id: u64, ? pub key: String, pub payload: ClientPayload, ? pub principal: Principal }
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

pub fn decode_client_line(line: &str) -> Result<ClientMessage, ProtocolError> {
    decode_line(line)
}

pub fn decode_host_line(line: &str) -> Result<HostMessage, ProtocolError> {
    decode_line(line)
}

fn decode_line<T: DeserializeOwned>(line: &str) -> Result<T, ProtocolError> {
    serde_json::from_str(line.trim_end()).map_err(|error| ProtocolError::decode(error.to_string()))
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

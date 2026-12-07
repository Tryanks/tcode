use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{Command, CommandResponse, EventEnvelope, Query, QueryResponse, Topic};

pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolError {
    pub code: String,
    pub message: String,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientMessage {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub payload: ClientPayload,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal: Option<Principal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum Principal {
    Full,
    Space {
        policy_revision: u64,
        space_id: String,
        space_name: String,
        project_ids: Vec<String>,
        device_id: String,
        device_name: String,
        policy: crate::SpacePolicy,
    },
    Machine {
        machine_id: String,
        machine_name: String,
    },
    Viewer {
        device_id: String,
        device_name: String,
    },
}

#[allow(clippy::large_enum_variant)] // Boxing would complicate the public contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum ClientPayload {
    Command(Command),
    Query(Query),
    Subscribe(Subscription),
    Unsubscribe(Subscription),
}

#[allow(clippy::large_enum_variant)] // Wire messages favor a direct typed API.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum HostMessage {
    Ack {
        id: u64,
        result: Result<CommandResponse, ProtocolError>,
    },
    QueryResult {
        id: u64,
        result: Result<QueryResponse, ProtocolError>,
    },
    Event(EventEnvelope),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_index: Option<String>,
    pub topic: Topic,
    pub after: Option<u64>,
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

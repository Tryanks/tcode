use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 40;
pub const MIN_PROTOCOL_VERSION: u32 = 40;

pub fn app_version() -> &'static str {
    option_env!("TCODE_BUILD_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BuildVersion {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app_version: String,
    #[serde(default)]
    pub protocol_version: u32,
    #[serde(default)]
    pub min_protocol_version: u32,
    #[serde(default, skip_serializing_if = "UpdateWay::is_unstated")]
    pub update: UpdateWay,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UpdateWay {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explanation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateMode {
    InPlace,
    DownloadOnly,
    NeedsElevation,
    Managed,
    Image,
    NotifyOnly,
}

impl UpdateMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::InPlace => "in_place",
            Self::DownloadOnly => "download_only",
            Self::NeedsElevation => "needs_elevation",
            Self::Managed => "managed",
            Self::Image => "image",
            Self::NotifyOnly => "notify_only",
        }
    }
}

impl UpdateWay {
    pub fn new(mode: UpdateMode) -> Self {
        Self {
            mode: mode.name().into(),
            ..Self::default()
        }
    }

    pub fn mode(&self) -> UpdateMode {
        match self.mode.as_str() {
            "in_place" => UpdateMode::InPlace,
            "download_only" => UpdateMode::DownloadOnly,
            "needs_elevation" => UpdateMode::NeedsElevation,
            "managed" => UpdateMode::Managed,
            "image" => UpdateMode::Image,
            _ => UpdateMode::NotifyOnly,
        }
    }

    fn is_unstated(&self) -> bool {
        *self == Self::default()
    }
}

impl BuildVersion {
    pub fn this_build(update: UpdateWay) -> Self {
        Self {
            app_version: app_version().into(),
            protocol_version: PROTOCOL_VERSION,
            min_protocol_version: MIN_PROTOCOL_VERSION,
            update,
        }
    }

    pub fn only_protocol(protocol_version: u32) -> Self {
        Self {
            protocol_version,
            min_protocol_version: protocol_version,
            ..Self::default()
        }
    }

    pub fn connects_with(&self, peer: &Self) -> bool {
        self.protocol_version >= peer.min_protocol_version
            && peer.protocol_version >= self.min_protocol_version
    }

    pub fn has_update_requests(&self) -> bool {
        !self.app_version.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateRequest {
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub when: String,
}

impl UpdateRequest {
    pub const NOW: &str = "now";
    pub const IDLE: &str = "idle";

    pub fn now(&self) -> bool {
        self.when == Self::NOW
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateReply {
    #[serde(default)]
    pub result: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<UpdateProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<BuildVersion>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateProgress {
    #[serde(default)]
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl UpdateReply {
    pub const STARTED: &str = "started";
    pub const WAITING: &str = "waiting";
    pub const CURRENT: &str = "current";
    pub const REFUSED: &str = "refused";

    pub const OFF: &str = "off";
    pub const NOT_ALLOWED: &str = "not_allowed";
    pub const UNAVAILABLE: &str = "unavailable";
    pub const FAILED: &str = "failed";

    pub fn refused(reason: impl Into<String>) -> Self {
        Self {
            result: Self::REFUSED.into(),
            reason: Some(reason.into()),
            ..Self::default()
        }
    }
}

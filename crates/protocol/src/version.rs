use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 50;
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

    pub fn takes_model_switches(&self) -> bool {
        self.protocol_version >= 41
    }

    pub fn takes_agent_titles(&self) -> bool {
        self.protocol_version >= 41
    }

    pub fn takes_cut_off_children(&self) -> bool {
        self.protocol_version >= 41
    }

    pub fn takes_dual(&self) -> bool {
        self.protocol_version >= 43
    }

    pub fn suggests_prompts(&self) -> bool {
        self.protocol_version >= 48
    }

    pub fn clones_projects(&self) -> bool {
        self.protocol_version >= 49
    }

    pub fn continues_on_restart(&self) -> bool {
        self.protocol_version >= 43
    }

    pub fn checks_tcode_apart(&self) -> bool {
        self.protocol_version >= 42
    }

    pub fn takes_usage_reports(&self) -> bool {
        self.protocol_version >= 47
    }

    pub fn takes_thread_messages(&self) -> bool {
        self.protocol_version >= 45
    }

    pub fn takes_network_proxy(&self) -> bool {
        self.protocol_version >= 43
    }

    pub fn takes_terminal_shell(&self) -> bool {
        self.protocol_version >= 50
    }
}

impl UpdateMode {
    pub fn updates_on_request(self) -> bool {
        matches!(self, Self::InPlace | Self::DownloadOnly)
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

impl UpdateProgress {
    pub const DOWNLOADING: &str = "downloading";
    pub const READY: &str = "ready";
    pub const WAITING: &str = "waiting";
    pub const APPLYING: &str = "applying";
    pub const DOWNLOADED: &str = "downloaded";
    pub const FAILED: &str = "failed";

    pub fn new(state: &str) -> Self {
        Self {
            state: state.into(),
            ..Self::default()
        }
    }

    pub fn is(&self, state: &str) -> bool {
        self.state == state
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppVersion {
    pub core: (u32, u32, u32),
    pub prerelease: bool,
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    let (Some(candidate), Some(current)) =
        (AppVersion::parse(candidate), AppVersion::parse(current))
    else {
        return false;
    };
    match candidate.core.cmp(&current.core) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => current.prerelease && !candidate.prerelease,
    }
}

impl AppVersion {
    pub fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim().strip_prefix('v').unwrap_or(raw.trim());
        let without_build = raw.split_once('+').map_or(raw, |(core, _)| core);
        let (core, prerelease) = match without_build.split_once('-') {
            Some((core, suffix)) if !suffix.is_empty() => (core, true),
            Some(_) => return None,
            None => (without_build, false),
        };
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            core: (major, minor, patch),
            prerelease,
        })
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum PreviewRequest {
    Open {
        url: Option<String>,
    },
    Navigate {
        url: String,
    },
    Status,
    Evaluate {
        js: String,
    },
    Click {
        selector: Option<String>,
        r#ref: Option<String>,
    },
    Type {
        selector: Option<String>,
        r#ref: Option<String>,
        text: String,
    },
    Resize {
        width: Option<u32>,
        height: Option<u32>,
    },
    Press {
        key: String,
        modifiers: Vec<String>,
    },
    Scroll {
        delta_x: f64,
        delta_y: f64,
        selector: Option<String>,
        r#ref: Option<String>,
    },
    WaitFor {
        selector: Option<String>,
        text: Option<String>,
        url_includes: Option<String>,
        timeout_ms: u64,
    },
    Snapshot,
    Screenshot {
        r#ref: Option<String>,
        full_page: bool,
    },
}

impl PreviewRequest {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Open { .. } => "open",
            Self::Navigate { .. } => "navigate",
            Self::Status => "status",
            Self::Evaluate { .. } => "evaluate",
            Self::Click { .. } => "click",
            Self::Type { .. } => "type",
            Self::Resize { .. } => "resize",
            Self::Press { .. } => "press",
            Self::Scroll { .. } => "scroll",
            Self::WaitFor { .. } => "wait_for",
            Self::Snapshot => "snapshot",
            Self::Screenshot { .. } => "screenshot",
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum PreviewResponse {
    Json(serde_json::Value),
    Image { mime: String, data_base64: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct PreviewClient {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_host: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PreviewTab {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct PreviewSession {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renderer: Option<PreviewClient>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<PreviewTab>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub user_acted_since_snapshot: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DevServer {
    pub port: u16,
    pub pid: u32,
    pub process: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

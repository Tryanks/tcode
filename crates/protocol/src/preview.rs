crate::wire::wire_types! {
    pub enum PreviewRequest @part {
        Open { url: Option<String> },
        Navigate { url: String },
        Status,
        Evaluate { js: String, ? timeout_ms: u64 },
        Click { selector: Option<String>, r#ref: Option<String> },
        Type { selector: Option<String>, r#ref: Option<String>, text: String },
        Resize { width: Option<u32>, height: Option<u32> },
        Press { key: String, modifiers: Vec<String> },
        Scroll { delta_x: f64, delta_y: f64, selector: Option<String>, r#ref: Option<String> },
        WaitFor { selector: Option<String>, text: Option<String>, url_includes: Option<String>, timeout_ms: u64 },
        Snapshot,
        Screenshot { r#ref: Option<String>, full_page: bool },
    }
    pub struct PreviewPart @default { ? pub r#ref: String, ? pub selector: String, ? pub from: u32 }
    pub enum PreviewResponse @part { Json(serde_json::Value), Image { mime: String, data_base64: String } }
    pub struct PreviewClient @hash { pub id: String, pub name: String, ! pub on_host: bool }
    pub struct PreviewTab { ? pub url: String, ? pub canvas: (u32, u32) }
    pub struct PreviewSession @default { pub session_id: String, ? pub renderer: PreviewClient, * pub tabs: PreviewTab, ! pub user_acted_since_snapshot: bool }
    pub struct DevServer { pub port: u16, pub pid: u32, pub process: String, ? pub cwd: String }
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

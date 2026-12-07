#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ProviderStatusKind {
    Ready,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AuthStatus {
    Authenticated,
    Unauthenticated,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ProviderProbeDiagnostic {
    MissingCli,
    FailedCli,
    Unauthenticated,
    IndeterminateAuth,
    SharedCredentials,
    MissingApiKey,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProviderAuth {
    pub status: AuthStatus,
    pub label: Option<String>,
    pub email: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProviderSnapshot {
    pub checked_at: Option<u64>,
    pub installed: bool,
    pub version: Option<String>,
    pub status: Option<ProviderStatusKind>,
    pub auth: Option<ProviderAuth>,
    pub diagnostic: Option<ProviderProbeDiagnostic>,
    pub message: Option<String>,
    pub checking: bool,
    #[serde(default)]
    pub login: Option<ProviderLogin>,
    #[serde(default)]
    pub binary: Option<String>,
    /// The oldest release Tcode supports, present when `version` is older.
    /// The CLI still runs; it may not work correctly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported_from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum ProviderLogin {
    Starting,
    AwaitingCode { url: Option<String> },
    AwaitingDevice { url: Option<String>, code: String },
    Finishing,
    Failed { message: String },
}

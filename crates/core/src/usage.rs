use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageWindowKind {
    /// The rolling 5-hour window (Claude "session", Codex 300-minute window).
    FiveHour,
    /// The rolling 7-day window (Claude "weekly_*", Codex 10080-minute window).
    Weekly,
    Other {
        minutes: u32,
    },
}

impl UsageWindowKind {
    pub fn from_minutes(minutes: u32) -> Self {
        match minutes {
            300 => Self::FiveHour,
            10_080 => Self::Weekly,
            other => Self::Other { minutes: other },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageWindow {
    pub kind: UsageWindowKind,
    /// A model-scoped sub-limit (e.g. Claude's separate "Fable" weekly
    /// window): the provider's display name for the scope. `None` for the
    /// account-wide window.
    pub scope: Option<String>,
    pub used_percent: f32,
    pub resets_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ProviderUsage {
    pub fetched_at: u64,
    pub plan: Option<String>,
    /// Windows in display order: account-wide 5h, account-wide weekly, then
    /// scoped windows. With `error` set they are the last successful fetch's
    /// windows, dated by `fetched_at`, or empty when there never was one.
    pub windows: Vec<UsageWindow>,
    /// Why the latest fetch produced no windows (provider error, not signed
    /// in, …). Presentation-free but human-readable; the UI shows it as-is.
    pub error: Option<String>,
}

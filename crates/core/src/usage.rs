crate::serde_types! {
    pub enum UsageWindowKind @copy @eq @hash @snake { FiveHour, Weekly, Other { minutes: u32 } }
    pub struct UsageWindow { kind: UsageWindowKind, scope: Option<String>, used_percent: f32, resets_at: Option<u64> }
    pub struct ProviderUsage @default { fetched_at: u64, plan: Option<String>, windows: Vec<UsageWindow>, error: Option<String> }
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

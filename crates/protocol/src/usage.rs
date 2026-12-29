use agent::ProviderKind;
use tcode_core::usage::{UsageCost, UsageTokens};

crate::wire::wire_types! {
    pub struct UsageScan { pub sources: Vec<UsageSource>, ? pub completed_at: u64 }
    pub struct UsageSource { pub provider: ProviderKind, ? pub profile_id: String, pub status: UsageSourceStatus }
    pub enum UsageSourceStatus @copy @tagged { Scanning, Ready, Unavailable(UsageUnavailable) }
    pub enum UsageUnavailable @copy @snake { NoLogs, AccountApiOnly, NoLogLocation, SharedDirectory, Unreadable, Storage }
    pub struct UsagePricing @default @copy { ? pub fetched_at: u64, pub failed: bool }
    pub struct UsageReport @default @part {
        ? pub pricing: UsagePricing,
        pub total: UsageTotals, pub accounts: Vec<AccountUsage>, pub models: Vec<ModelUsage>,
        pub projects: Vec<ProjectUsage>, pub buckets: Vec<UsageTotals>,
    }
    pub struct UsageTotals @default @part { pub tokens: UsageTokens, pub sessions: u64, ? pub cost: UsageCost }
    pub struct AccountUsage @part {
        pub provider: ProviderKind, pub profile_id: String,
        pub usage: UsageTotals, pub buckets: Vec<UsageTotals>,
    }
    pub struct ModelUsage @part { pub provider: ProviderKind, ? pub model_provider: String, ? pub model: String, pub usage: UsageTotals }
    pub struct ProjectUsage @part { ? pub project_id: String, pub usage: UsageTotals }
}

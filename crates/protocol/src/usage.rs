use agent::ProviderKind;
use tcode_core::usage::UsageTokens;

crate::wire::wire_types! {
    pub struct UsageScan { pub sources: Vec<UsageSource>, ? pub completed_at: u64 }
    pub struct UsageSource { pub provider: ProviderKind, ? pub profile_id: String, pub status: UsageSourceStatus }
    pub enum UsageSourceStatus @copy @tagged { Scanning, Ready, Unavailable(UsageUnavailable) }
    pub enum UsageUnavailable @copy @snake { NoLogs, AccountApiOnly, NoLogLocation, SharedDirectory, Unreadable, Storage }
    pub struct UsageReport @default {
        pub total: UsageTotals, pub accounts: Vec<AccountUsage>, pub models: Vec<ModelUsage>,
        pub projects: Vec<ProjectUsage>, pub buckets: Vec<UsageTotals>,
    }
    pub struct UsageTotals @default { pub tokens: UsageTokens, pub sessions: u64 }
    pub struct AccountUsage { pub provider: ProviderKind, pub profile_id: String, pub usage: UsageTotals }
    pub struct ModelUsage { pub provider: ProviderKind, ? pub model_provider: String, ? pub model: String, pub usage: UsageTotals }
    pub struct ProjectUsage { ? pub project_id: String, pub usage: UsageTotals }
}

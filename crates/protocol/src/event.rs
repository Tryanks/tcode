use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use agent::{
    ApprovalRequest, OptionDescriptor, OptionSelection, PlanStep, ProviderCommand, ProviderKind,
    RewindMode, TokenUsage,
};
use serde::{Deserialize, Serialize};
use tcode_core::{
    git::{GitAction, GitStatus},
    project::{Project, SessionMeta, WorktreeInfo},
    provider_status::ProviderSnapshot,
    session::{LatestActivity, PendingUserInput, ReviewComment, RunningTurn, StoredEvent},
    settings::Settings,
    settlement::{AgentDelivery, AgentExecution, AgentReport},
    ui::{TerminalSplitDirection, WorkspaceMode},
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum Topic {
    SessionEvents {
        session_id: String,
    },
    SessionStatus {
        session_id: String,
    },
    SessionPlan {
        session_id: String,
    },
    Index,
    SpaceIndex {
        space_id: String,
    },
    Scope,
    Settings,
    Providers,
    GitStatus {
        session_id: String,
    },
    RuntimeEvents,

    Terminal {
        terminal_id: u64,
    },
    CommandOutput {
        session_id: String,
        item_id: String,
        cols: u16,
    },
    Preview {
        client: crate::PreviewClient,
    },
    PreviewSession {
        session_id: String,
    },
    /// The listeners on the host a thread's preview offers to open, most
    /// relevant to the thread first. The host reads them only while
    /// something subscribes.
    DevServers {
        session_id: String,
    },
    ExternalImport {
        project_id: String,
    },
    /// The machine's hosting state, for a full device: answered on subscribe
    /// and pushed after every change but its invitation's countdown and its
    /// Traverse status. The transport that owns hosting answers it, not the
    /// runtime.
    Hosting,
    StorageMigration,
    DiskUsage,
    /// The projects moving from this machine to another, and how each move
    /// that ended in the host's run ended: answered on subscribe and pushed
    /// after every change.
    ProjectMoves,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    /// Present only on subscription replies; mux routes these to their requester.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<u64>,
    pub topic: Topic,
    pub event: ServerEvent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum ServerEvent {
    /// The host's whole terminal grid, sent on subscribe and after a restart.
    TerminalFrame {
        terminal_id: u64,
        frame: Box<crate::terminal::TerminalFrame>,
    },
    TerminalDelta {
        terminal_id: u64,
        delta: Box<crate::terminal::TerminalDelta>,
    },
    /// The whole rendered screen of a [`Topic::CommandOutput`], with no cursor
    /// and trailing blank rows trimmed: the answer to subscribing, and a push
    /// when its subscribers may hold different screens.
    CommandOutputReplaced(Box<crate::terminal::TerminalFrame>),
    CommandOutputDelta(Box<crate::terminal::TerminalDelta>),
    PreviewRequest {
        request_id: u64,
        session_id: String,
        request: crate::PreviewRequest,
    },
    PreviewRequestCancelled {
        request_id: u64,
    },
    PreviewRenderingReplaced(Vec<crate::PreviewSession>),
    /// A [`Topic::PreviewSession`]'s whole state: the answer to subscribing,
    /// and a push after every change.
    PreviewSessionReplaced(crate::PreviewSession),
    DevServersReplaced(Vec<crate::DevServer>),
    SessionEvent(StoredEvent),
    SessionStatusReplaced(Box<SessionStatus>),
    SessionUsageChanged {
        usage: Option<TokenUsage>,
        context_window: Option<u64>,
    },
    SessionPlanReplaced(SessionPlan),
    ProvidersReplaced(ProvidersStatus),
    ProviderUsageChanged {
        provider_usage: HashMap<String, tcode_core::usage::ProviderUsage>,
        usage_checking: HashSet<String>,
    },
    GitStatusReplaced(GitStatusStatus),
    IndexUpsertSession(Box<SessionMeta>),
    IndexUpsertProject(Project),
    IndexSummaryReplaced(IndexSummary),
    IndexActivitiesChanged {
        upserts: HashMap<String, SessionActivity>,
        removed: Vec<String>,
    },
    IndexUnchanged {
        fingerprint: String,
        archived_revision: u64,
    },
    IndexRemoveSession {
        session_id: String,
    },
    IndexRemoveProject {
        project_id: String,
    },
    SettingsReplaced(Settings),
    HostingReplaced(Box<crate::HostingState>),
    LastVisitedChanged(HashMap<String, u64>),
    Runtime(RuntimeNotification),

    RewindPrefill {
        session_id: String,
        client_id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<String>,
    },
    /// Records standing for the log cursors `from..end`. A cursor is the
    /// position of a stored row of the log, and a row without a readable
    /// record stands for none; the host may also merge or drop records whose
    /// effect a later record in the log repeats, so `records` can be shorter
    /// than the range. A reply to a subscription ends at `total`: it starts
    /// at the subscriber's cursor when what follows that fits one reply, and
    /// is otherwise the log's tail, as a subscriber without a cursor gets.
    SessionSnapshot {
        from: u64,
        end: u64,
        records: Vec<StoredEvent>,
        total: u64,
        total_turns: u64,
        truncated: bool,
    },
    SessionHistoryError(crate::ProtocolError),
    IndexSnapshot(IndexSnapshot),
    ScopeSnapshot {
        scope: Scope,
        host_unix_ms: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        view_only: bool,
    },
    SettingsSnapshot(Settings),
    /// The current (or latest) external-import run for one project. `None`
    /// means no run has ever started, or the project is gone. Only the latest
    /// run is retained, so a subscriber that attaches after a fast completion
    /// still recovers the outcome from the subscription snapshot.
    ExternalImportStatusReplaced {
        project_id: String,
        status: Option<ExternalImportStatus>,
    },
    StorageMigrationReplaced(Option<StorageMigration>),
    DiskUsageReplaced(DiskUsageState),
    ProjectMovesReplaced(crate::ProjectMovesState),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum Scope {
    Full,
    Space {
        space_id: String,
        space_name: String,
        projects: Vec<Project>,
        providers: Vec<ScopedProviderChoice>,
        policy: crate::SpacePolicy,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScopedProviderChoice {
    pub provider: ProviderKind,
    pub profile_id: Option<String>,
    pub name: String,
    pub models: Vec<agent::ModelSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalImportStatus {
    pub run_id: u64,
    pub state: ExternalImportState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageMigration {
    pub moved: u64,
    pub total: u64,
    /// The move is paused until the disk has room for it.
    pub waiting_for_space: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskUsageState {
    /// `None` until the first measurement ends.
    pub last: Option<DiskUsage>,
    pub measuring: bool,
}

/// What the host's data and its providers' took on its disk when measured,
/// as the host's `disk_usage` service counts it: a symbolic link counts as
/// itself, never as what it points at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskUsage {
    pub measured_at: u64,
    pub tcode: TcodeDiskUsage,
    pub providers: Vec<ProviderDiskUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TcodeDiskUsage {
    pub dir: String,
    pub conversations: u64,
    pub images: u64,
    pub worktrees: u64,
    pub other: u64,
}

impl TcodeDiskUsage {
    pub fn total(&self) -> u64 {
        self.conversations + self.images + self.worktrees + self.other
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderDiskUsage {
    pub provider: ProviderKind,
    pub bytes: u64,
    pub accounts: Vec<AccountDiskUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountDiskUsage {
    pub profile_id: String,
    pub dirs: Vec<String>,
    pub bytes: u64,
    pub parts: Vec<DiskUsagePart>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskUsagePart {
    pub name: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum ExternalImportState {
    Progress {
        done: usize,
        total: usize,
        tool: String,
    },
    Finished {
        imported: usize,
        skipped: usize,
        /// The threads that could not be imported, and why.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        failed: Vec<ImportFailure>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportFailure {
    pub file: PathBuf,
    pub error: String,
}

/// Full provider/settings-page read projection.
///
/// Provider state changes infrequently and its pieces are consumed together,
/// so hosts replace this single value after any covered mutation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ProvidersStatus {
    pub model_catalogs: HashMap<ProviderKind, Vec<agent::ModelSpec>>,
    pub models_loading: HashMap<ProviderKind, bool>,
    /// Why the latest listing of a provider's models failed, as the harness
    /// or the process said; its catalog is the one listed before, if any.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub model_errors: HashMap<ProviderKind, String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub model_problems: HashMap<ProviderKind, Vec<String>>,
    /// Each installed ACP agent's own models, by agent id, as it last listed
    /// them; an agent that never did is absent.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub acp_models: HashMap<String, Vec<agent::ModelSpec>>,
    pub provider_versions: HashMap<ProviderKind, ProviderVersionStatus>,
    pub update_run: Option<ProviderUpdateRun>,
    pub tcode_update: TcodeUpdateStatus,
    pub provider_snapshots: HashMap<String, ProviderSnapshot>,
    /// Latest account usage per profile id (Codex / Claude Code / Antigravity).
    pub provider_usage: HashMap<String, tcode_core::usage::ProviderUsage>,
    pub usage_checking: HashSet<String>,
    pub acp_marketplace_items: Vec<AcpMarketplaceItem>,
    pub acp_registry_error: Option<String>,
    /// Whether the host holds a registry index, fetched or cached. Until it
    /// does, `acp_marketplace_items` is empty because nothing is known yet.
    pub acp_registry_loaded: bool,
    pub acp_installing: HashSet<String>,
    pub providers_checked_at: Option<u64>,
    pub providers_checking: bool,
    /// Environment-variable names present for each profile. Values never cross
    /// the protocol boundary.
    pub secret_names: HashMap<String, HashSet<String>>,
    /// Why the host's saved secrets could not be read: then no name above is
    /// saved as far as clients can tell, and the host saves none.
    pub secrets_unreadable: Option<String>,
    /// Why the login shell's environment could not be read when the host
    /// started: harnesses are then looked up on the `PATH` it was launched
    /// with, which may not hold them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_shell_unread: Option<String>,
    pub plugins: Vec<ProviderPluginCatalog>,
    pub harnesses: Vec<HarnessDescription>,
}

impl ProvidersStatus {
    pub fn thread_models(
        &self,
        provider: ProviderKind,
        acp_agent_id: Option<&str>,
    ) -> &[agent::ModelSpec] {
        match acp_agent_id {
            Some(id) => self.acp_models.get(id),
            None => self.model_catalogs.get(&provider),
        }
        .map_or(&[], Vec::as_slice)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessDescription {
    pub provider: ProviderKind,
    pub acp_agent_id: Option<String>,
    pub binary_name: Option<String>,
    pub launch_summary: Option<String>,
    pub install_command: Option<String>,
    pub doctor_command: Option<String>,
    pub sign_in_command: Option<String>,
    pub config_dir_env: Option<String>,
    pub default_config_dir: Option<String>,
    pub endpoint: Option<EndpointDescription>,
    pub toggles: Vec<String>,
    pub account_login: bool,
    pub launch_args: bool,
    pub plugins: PluginsDescription,
    /// Each account keeps its plugins in its own home; otherwise every
    /// account shares one.
    pub home_path: bool,
    pub mcp_servers: bool,
    pub native_computer_use: bool,
    pub native_mcp_config: bool,
    pub permission: Option<HarnessPermission>,
    /// A newer version of an ACP agent in the registry.
    pub registry_update: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginsDescription {
    pub actions: Vec<agent::PluginActionKind>,
    pub marketplaces: bool,
    /// The native scopes plugins are installed or enabled in, in the
    /// harness's order.
    pub scopes: Vec<agent::PluginScope>,
    pub source_install: bool,
    pub unmanaged: Option<agent::UnmanagedPluginsKind>,
}

impl PluginsDescription {
    fn of(management: agent::PluginManagement) -> Self {
        Self {
            actions: management.actions.to_vec(),
            marketplaces: management.marketplaces,
            scopes: management.scopes.to_vec(),
            source_install: management.source_install,
            unmanaged: management.unmanaged.map(|unmanaged| unmanaged.kind),
        }
    }

    pub fn manages(&self) -> bool {
        !self.actions.is_empty() || self.marketplaces
    }

    pub fn supports(&self, action: agent::PluginActionKind) -> bool {
        self.actions.contains(&action)
    }
}

/// A harness's permission control, as its adapter publishes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessPermission {
    pub id: String,
    pub options: Vec<agent::SelectOption>,
    pub recommended: Option<String>,
}

impl HarnessPermission {
    fn of(provider: ProviderKind) -> Option<Self> {
        match agent::permission_control(provider)? {
            agent::OptionDescriptor::Select {
                id,
                options,
                recommended,
                ..
            } if options.len() > 1 => Some(Self {
                id,
                options,
                recommended,
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointDescription {
    pub base_url_env: String,
    pub key_env: String,
    pub model_env: Option<String>,
    pub profiles: bool,
    pub presets: Vec<EndpointPresetDescription>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointPresetDescription {
    pub name: String,
    pub base_url: String,
    pub model: Option<String>,
}

impl HarnessDescription {
    pub fn native(provider: ProviderKind) -> Self {
        let facts = provider.harness();
        let caps = provider.caps();
        let text = |value: Option<&str>| value.map(str::to_owned);
        Self {
            provider,
            acp_agent_id: None,
            binary_name: Some(facts.binary_name.to_owned()).filter(|name| !name.is_empty()),
            launch_summary: None,
            install_command: text(facts.install_command),
            doctor_command: text(facts.doctor_command),
            sign_in_command: text(facts.sign_in_command),
            config_dir_env: text(facts.config_dir_env).filter(|_| caps.home_path),
            default_config_dir: text(facts.default_config_dir),
            endpoint: facts.endpoint.map(|endpoint| EndpointDescription {
                base_url_env: endpoint.base_url_env.to_owned(),
                key_env: endpoint.key_envs[0].to_owned(),
                model_env: text(endpoint.model_env),
                profiles: endpoint.profiles,
                presets: endpoint
                    .presets
                    .iter()
                    .map(|preset| EndpointPresetDescription {
                        name: preset.name.to_owned(),
                        base_url: preset.base_url.to_owned(),
                        model: text(preset.model),
                    })
                    .collect(),
            }),
            toggles: facts.toggles.iter().map(|id| (*id).to_owned()).collect(),
            account_login: caps.account_login,
            launch_args: caps.launch_args,
            plugins: PluginsDescription::of(caps.plugin_management),
            home_path: caps.home_path,
            mcp_servers: caps.mcp_servers,
            native_computer_use: caps.native_computer_use,
            native_mcp_config: facts.native_mcp.is_some(),
            permission: HarnessPermission::of(provider),
            registry_update: None,
        }
    }

    pub fn offers_endpoint_profiles(&self) -> bool {
        self.endpoint
            .as_ref()
            .is_some_and(|endpoint| endpoint.profiles)
    }
}

/// One provider profile's native plugin catalog. The native CLI's own files
/// are the truth; the host only keeps the last listing in memory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderPluginCatalog {
    pub profile_id: String,
    /// The project directory the catalog was listed from; `None` lists from
    /// outside any project, so only user scope is offered.
    pub context_cwd: Option<PathBuf>,
    pub marketplaces: Vec<agent::ProviderPluginMarketplace>,
    pub marketplace_actions: Vec<agent::MarketplaceAction>,
    pub entries: Vec<agent::ProviderPluginEntry>,
    pub errors: Vec<String>,
    pub state: PluginCatalogState,
    pub loading: bool,
    pub pending: Vec<String>,
    pub challenges: Vec<PluginChallenge>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum PluginCatalogState {
    Fresh,
    Stale { reason: PluginStaleReason },
    Error { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginStaleReason {
    NotLoaded,
    ContextChanged,
    Changed,
    /// The user stopped the listing before it finished.
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginChallenge {
    pub op_id: RuntimeOperationId,
    pub profile_id: String,
    pub entry_id: String,
    pub kind: PluginChallengeKind,
    pub native_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum PluginChallengeKind {
    AcceptCommand {
        command: String,
        sha256: String,
        mode: Option<String>,
    },
    ConfirmDestructive {
        uninstalls: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum PluginOperationTarget {
    Plugin {
        action: agent::PluginActionKind,
        scope: agent::PluginScope,
        plugin: String,
    },
    AddMarketplace {
        source: String,
    },
    RemoveMarketplace {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderUpdateRun {
    pub total: usize,
    pub completed: usize,
    pub current: Option<ProviderKind>,
    pub failed: Vec<ProviderKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderUpdateAvailable {
    pub provider: ProviderKind,
    pub version: String,
    pub automatic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ProviderVersionStatus {
    pub installed: Option<String>,
    pub latest: Option<String>,
    pub update_available: bool,
    /// Why the latest version could not be looked up, in the words of what
    /// failed; then `latest` is not known, and nothing says there is no
    /// newer one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_error: Option<String>,
    pub checking: bool,
    pub updating: bool,
    pub update_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_command_summary: Option<String>,
    pub update_requires_terminal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TcodeUpdateStatus {
    pub current: String,
    pub latest: Option<String>,
    pub release_url: Option<String>,
    pub update_available: bool,
    /// Why the latest release could not be looked up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_error: Option<String>,
    pub checking: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpMarketplaceItem {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub installed: bool,
    pub installing: bool,
    pub supported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct GitStatusStatus {
    pub status: Option<GitStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub busy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForkAvailability {
    Available,
    Unsupported,
    Empty,
    Running,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionActivity {
    pub working: bool,
    pub turn_running: bool,
    #[serde(default, skip_serializing_if = "BackgroundActivity::is_idle")]
    pub background: BackgroundActivity,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unsettled: u32,
    #[serde(default, skip_serializing_if = "ThreadWakes::is_empty")]
    pub wakes: ThreadWakes,
    pub waiting_for_approval: bool,
    pub waiting_for_input: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asking: Vec<SubagentAsking>,
    pub settle_blocked: bool,
    pub failed: bool,
    pub unread: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<u64>,
    pub fork: ForkAvailability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_activity: Option<LatestActivity>,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentAsking {
    pub item_id: String,
    pub agent_type: String,
    pub description: String,
    pub kind: AskingKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskingKind {
    Approval,
    Question,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundActivity {
    pub tasks: u32,
    pub agents: u32,
}

impl BackgroundActivity {
    pub fn is_idle(&self) -> bool {
        self.tasks == 0 && self.agents == 0
    }

    pub fn count(&self) -> u32 {
        self.tasks + self.agents
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadWakes {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pull_requests: Vec<tcode_core::pull_request::PullRequestKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_at: Option<u64>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub notify: u32,
}

impl ThreadWakes {
    pub fn is_empty(&self) -> bool {
        self.pull_requests.is_empty() && self.scheduled_at.is_none() && self.notify == 0
    }
}

/// One provider-native subagent recorded in a thread's full history, as its
/// host reports it independently of any paginated history window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeSubagentStatus {
    pub item_id: String,
    pub agent_type: String,
    pub description: String,
    pub status: agent::ItemStatus,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundTaskStatus {
    pub task: agent::BackgroundTask,
    /// The harness lists it, so a stop can reach it. One it does not is
    /// known only by its call, and `task.id` is the call's.
    pub listed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopping_since: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ended: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentStatus {
    pub execution: AgentExecution,
    pub delivery: AgentDelivery,
    pub report: AgentReport,
    /// When its latest run started and ended (unix ms); an end before the
    /// start belongs to an earlier run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_completed_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionPlan {
    pub session_id: String,
    pub steps: Vec<PlanStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explanation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionStatus {
    pub session_id: String,
    pub title: String,
    pub cwd: PathBuf,
    pub attachments_dir: PathBuf,
    pub provider: ProviderKind,
    pub requested_model: Option<String>,
    pub requested_profile_id: Option<String>,
    pub acp_agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collaboration_id: Option<String>,
    pub project_id: Option<String>,
    pub queued_messages: Vec<QueuedMessageStatus>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub background_tasks: Vec<BackgroundTaskStatus>,
    /// Provider-native subagents recorded across the thread's full history,
    /// oldest first: clients hold only a paginated window of entries and
    /// cannot discover spawns outside it from the timeline alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub native_subagents: Vec<NativeSubagentStatus>,
    pub review_comment_drafts: Vec<ReviewComment>,
    pub terminals: Vec<TerminalStatus>,
    pub active_terminal_id: Option<u64>,
    pub terminal_splits: Vec<TerminalSplitStatus>,
    pub terminal_contexts: Vec<TerminalContextStatus>,
    pub terminal_open: bool,
    pub terminal_height: f32,
    pub delivery_in_flight: Option<u64>,
    pub activity: SessionActivity,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preparing_turn: bool,
    pub stopping: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopping_since: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_retry: Option<agent::TurnRetry>,
    /// The harness's standing goal (Codex `thread/goal`, Claude Code `/goal`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<agent::Goal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal_control: Option<agent::GoalControl>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual_compaction: bool,
    /// The option descriptors' labels are the harness's own words, shown as
    /// it gave them; otherwise Tcode wrote them, in English.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub harness_option_labels: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_control: Option<agent::BackgroundControl>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rewind: Option<RewindStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork_at: Option<ForkStatus>,
    /// Queued messages wait, after a rewind, until the user sends the next
    /// message.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub queue_held: bool,
    pub checkout_blocked: bool,
    pub conversation_read_only: bool,
    pub terminal_limit_reached: bool,
    pub terminal_split_available: bool,
    pub usage: Option<TokenUsage>,
    pub context_window: Option<u64>,
    /// The live turn and the requests it waits on. A client's fold of a
    /// history window can place them but cannot decide them: the window may
    /// begin after they opened, and a provider can stop without a record.
    pub running_turn: Option<RunningTurn>,
    pub pending_approvals: Vec<ApprovalRequest>,
    pub pending_user_input: Option<PendingUserInput>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub child_requests: Vec<ChildRequests>,
    #[serde(rename = "supports_steering")]
    pub steering_supported: bool,
    pub provider_option_descriptors: Vec<OptionDescriptor>,
    /// The value each option runs at: while a harness runs, what it reported,
    /// or for an option of `provider_option_unconfirmed` what Tcode sent it;
    /// an option it reports has none until it has. With none running, what a
    /// launch sends: the thread's choice, else the option's default.
    pub provider_option_selections: Vec<OptionSelection>,
    /// The options whose running value the harness does not report, so that
    /// only what Tcode sent is known of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provider_option_unconfirmed: Vec<String>,
    pub provider_option_requested_selections: Vec<OptionSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_model: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub model_unconfirmed: bool,
    pub provider_commands: Vec<ProviderCommand>,
    pub git_branch: Option<String>,
    pub branches: Vec<String>,
    pub draft: bool,
    pub draft_workspace: WorkspaceMode,
    pub worktree: Option<WorktreeInfo>,
    pub preparing_worktree: bool,
    pub relay_confirmation: Option<(String, String)>,
    pub model_pending_restart: bool,
    pub options_pending_restart: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub injected_tools: Option<InjectedTools>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<ControlStatus>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChildRequests {
    pub child_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approvals: Vec<ApprovalRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_input: Option<PendingUserInput>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkStatus {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub blocked: bool,
    /// The session the thread is in has no such fork: only the turns of a
    /// session a handoff left do ([`tcode_core::session::Timeline::left_session`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub left_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RewindStatus {
    /// What a rewind restores, in the order the panel offers them.
    pub modes: Vec<RewindMode>,
    pub first_turn_conversation: bool,
    pub steer_targets: bool,
    pub later_history: agent::LaterHistory,
    pub preview: agent::RewindPreviewKind,
    pub restores_command_edits: bool,
    /// Why no rewind can start now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<RewindBlocked>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<PendingRewind>,
}

impl RewindStatus {
    pub fn offers(&self, mode: RewindMode, turn: usize, steer: bool) -> bool {
        self.modes.contains(&mode)
            && (!steer || (self.steer_targets && mode == RewindMode::Conversation))
            && (turn > 0 || steer || self.first_turn_conversation || !mode.includes_conversation())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RewindBlocked {
    InProgress,
    Delivering,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingRewind {
    pub checkpoint_id: String,
    pub mode: RewindMode,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undo: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlStatus {
    pub self_settle: Option<tcode_core::control::SelfSettleGrant>,
    pub tools_offered: bool,
}

pub use tcode_core::control::ControlActivityEntry;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InjectedTools {
    pub tools: Vec<(String, String)>,
    /// Which server offers them: `tools` holds each server's tools together, in this order.
    pub servers: Vec<InjectedServer>,
    pub attached: bool,
    pub instructions: Vec<InjectedInstructions>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InjectedServer {
    pub name: String,
    pub tools: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InjectedInstructions {
    pub channel: InjectedChannel,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InjectedChannel {
    Linking(agent::InstructionChannel),
    Collaboration(agent::InstructionChannel),
    McpServer(String),
    /// Codex's thread `developerInstructions`.
    DeveloperInstructions,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalStatus {
    pub id: u64,
    pub title: String,
    pub exited: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSplitStatus {
    pub first: u64,
    pub second: u64,
    pub direction: TerminalSplitDirection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalContextStatus {
    pub id: u64,
    pub terminal_label: String,
    pub line_start: usize,
    pub line_end: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedMessageStatus {
    pub id: u64,
    pub editable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_key: Option<String>,
    pub text: String,
    pub fire_at_unix_secs: Option<u64>,
    /// Held because the space it was sent from does not allow the thread's
    /// setup as it stands; it goes once the thread or the space allows it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub space_held: bool,
}

/// Every project, and the unarchived threads that descend from no settled
/// thread and are none themselves ([`tcode_core::thread_sort::in_index`]).
/// Settled threads are read a page at a time with
/// [`crate::Query::SettledSessions`], a thread outside the index and what it
/// started with [`crate::Query::ThreadFamily`], and archived threads with
/// [`crate::Query::ArchivedSessions`]. After the snapshot the topic carries
/// every unarchived thread's changes, in the index or not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexSnapshot {
    #[serde(flatten)]
    pub summary: IndexSummary,
    pub sessions: Vec<SessionMeta>,
    pub projects: Vec<Project>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexSummary {
    pub activity: HashMap<String, SessionActivity>,
    pub title_generating: HashSet<String>,
    pub archived_counts: HashMap<String, usize>,
    pub settled_counts: HashMap<String, usize>,
    pub outside_updated_at: HashMap<String, u64>,
    pub worktree_shared: HashSet<String>,
    pub archived_revision: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionPage {
    pub sessions: Vec<SessionMeta>,
    pub activity: HashMap<String, SessionActivity>,
    pub worktree_shared: HashSet<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SettledScope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Projects left out of every project's threads, in id order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub except_projects: Vec<String>,
}

impl SettledScope {
    pub fn holds(&self, project_id: Option<&str>) -> bool {
        match (&self.project_id, project_id) {
            (Some(scope), of) => of == Some(scope),
            (None, Some(of)) => !self.except_projects.iter().any(|id| id == of),
            (None, None) => true,
        }
    }
}

/// The settled thread a page of settled threads continues after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettledCursor {
    pub at: u64,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArchivedSessions {
    pub sessions: Vec<SessionMeta>,
    pub worktree_shared: HashSet<String>,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum RuntimeNotification {
    Error(RuntimeError),
    Notice(RuntimeNotice),
    Toast(RuntimeToast),
    Effect(RuntimeEffect),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum RuntimeEffect {
    ApplyLocale { language: Option<String> },
    CopyToClipboard { text: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RuntimeOperationId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitActionRequest {
    pub session_id: String,
    pub action: GitAction,
    pub message: Option<String>,
    pub included: Option<Vec<String>>,
    pub feature_branch: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeWorktreeFailure {
    Missing,
    DirtyWorktree,
    DestinationDetached,
    DirtyDestination,
    DivergedConflict,
    Git,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum RuntimeToast {
    PullRequestWatch {
        session_id: String,
        number: u64,
        notice: tcode_core::pull_request_watch::WatchNotice,
    },
    /// How a write to a native stack ended after its command was answered: a followed merge,
    /// a rebase, or an unconfirmed merge a sync has since read. `session_id` is the thread
    /// `target` is opened from.
    PullRequestStack {
        session_id: String,
        target: tcode_core::pull_request::PullRequestKey,
        stack: u64,
        layers: Vec<u64>,
        base: String,
        result: crate::PullRequestActionResult,
        /// A merge that ended after the host stopped following it.
        late: bool,
    },
    ProviderUpdatesAvailable {
        updates: Vec<ProviderUpdateAvailable>,
    },
    ProviderUpdateStarted {
        operation: RuntimeOperationId,
        run: ProviderUpdateRun,
    },
    ProviderUpdateProgress {
        operation: RuntimeOperationId,
        run: ProviderUpdateRun,
    },
    ProviderUpdateFinished {
        operation: RuntimeOperationId,
        run: ProviderUpdateRun,
    },
    ProviderUpdateCancelled {
        operation: RuntimeOperationId,
        run: ProviderUpdateRun,
    },
    GitBusy,
    GitStarted {
        operation: RuntimeOperationId,
        action: GitAction,
    },
    GitSucceeded {
        operation: RuntimeOperationId,
        action: GitAction,
    },
    GitFailed {
        operation: RuntimeOperationId,
        detail: String,
        retry: GitActionRequest,
    },
    CommitMessageGenerated {
        message: String,
    },
    CommitMessageFailed {
        detail: String,
    },
    AcpInstallStarted {
        operation: RuntimeOperationId,
        id: String,
        name: String,
    },
    AcpInstallSucceeded {
        operation: RuntimeOperationId,
        name: String,
    },
    AcpInstallFailed {
        operation: RuntimeOperationId,
        name: String,
        detail: String,
    },
    /// The user stopped it before the download ended.
    AcpInstallCancelled {
        operation: RuntimeOperationId,
        name: String,
    },
    PluginOperationStarted {
        operation: RuntimeOperationId,
        profile_id: String,
        target: PluginOperationTarget,
    },
    PluginOperationSucceeded {
        operation: RuntimeOperationId,
        profile_id: String,
        target: PluginOperationTarget,
    },
    PluginOperationFailed {
        operation: RuntimeOperationId,
        profile_id: String,
        target: PluginOperationTarget,
        detail: String,
    },
    /// The user stopped it before the harness's command ended.
    PluginOperationCancelled {
        operation: RuntimeOperationId,
        profile_id: String,
        target: PluginOperationTarget,
    },
}

/// A possible orphaned worktree left where it is, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOrphan {
    pub path: PathBuf,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum RuntimeError {
    External(String),
    PersistSettings {
        error: String,
    },
    SettingsUnreadable {
        error: String,
    },
    FileUnreadable {
        error: String,
    },
    McpUnavailable {
        error: String,
    },
    TerminalStart {
        error: String,
    },
    TerminalRestart {
        error: String,
    },
    PersistProject {
        error: String,
    },
    WorktreeRemove {
        error: String,
    },
    OrphanSweepSkipped {
        error: String,
    },
    OrphansLeft {
        left: Vec<LeftOrphan>,
    },
    MoveLeftBehind {
        error: String,
    },
    DeleteSession {
        error: String,
    },
    DeleteProject {
        error: String,
    },
    PersistEvent {
        error: String,
    },
    WorktreeAdd {
        error: String,
    },
    PersistSession {
        error: String,
    },
    TitleGenerationFailed,
    TitleGenerationEmpty,
    TitleAttachmentUnreadable {
        path: PathBuf,
        error: String,
    },
    ProcessGone,
    SteerUnsupported {
        agent: String,
    },
    DirtyTree,
    ProviderStart {
        harness: String,
        error: String,
    },
    /// The provider's CLI is a Windows batch file Tcode cannot start as what
    /// it runs, and one of its arguments spans lines, which a batch file
    /// cannot be given.
    ProviderBatchLineBreak {
        program: PathBuf,
    },
    /// A provider could not start because the thread's working directory is
    /// gone; `project_id` lets a client offer to re-point or remove the project.
    WorkingDirectoryMissing {
        session_id: String,
        project_id: Option<String>,
        cwd: PathBuf,
    },
    ProviderClosed {
        harness: String,
        reason: Option<String>,
    },
    PersistSessionIndex {
        error: String,
    },
    ProviderMessage(String),
    ProfileConfig {
        error: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum RuntimeNotice {
    UsageLimitReached {
        harness: String,
    },
    TcodeUpdateAvailable {
        version: String,
    },
    SwitchedBranch {
        branch: String,
    },
    WorktreeSeeded {
        copied_files: usize,
        skipped: Vec<String>,
    },
    WorktreeMergedFastForward,
    WorktreeMergedCommit,
    WorktreeMergeFailed {
        reason: MergeWorktreeFailure,
        detail: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeSeverity {
    Success,
    Warning,
}

impl RuntimeNotice {
    pub fn severity(&self) -> NoticeSeverity {
        match self {
            Self::UsageLimitReached { .. } | Self::WorktreeMergeFailed { .. } => {
                NoticeSeverity::Warning
            }
            Self::TcodeUpdateAvailable { .. }
            | Self::SwitchedBranch { .. }
            | Self::WorktreeSeeded { .. }
            | Self::WorktreeMergedFastForward
            | Self::WorktreeMergedCommit => NoticeSeverity::Success,
        }
    }
}

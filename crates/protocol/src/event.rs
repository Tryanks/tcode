use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use agent::{
    ApprovalRequest, DualRole, OptionDescriptor, OptionSelection, PlanStep, ProviderCommand,
    ProviderKind, RewindMode, TokenUsage,
};
use tcode_core::{
    git::{GitAction, GitStatus},
    project::{Project, SessionMeta, WorktreeInfo},
    provider_status::ProviderSnapshot,
    session::{
        LatestActivity, MessageOrigin, PendingUserInput, ReviewComment, RunningTurn, StoredEvent,
        ThreadRef,
    },
    settings::Settings,
    settlement::{AgentDelivery, AgentExecution, AgentReport},
    ui::{TerminalSplitDirection, WorkspaceMode},
};

pub use tcode_core::control::ControlActivityEntry;

crate::wire::wire_types! {
    pub enum Topic @hash @tagged {
        SessionEvents { session_id: String }, SessionStatus { session_id: String }, SessionPlan { session_id: String },
        Index, SpaceIndex { space_id: String }, Scope, Settings, Providers,
        GitStatus { session_id: String }, RuntimeEvents,
        Terminal { terminal_id: u64 },
        CommandOutput { session_id: String, item_id: String, cols: u16 },
        Preview { client: crate::PreviewClient }, PreviewSession { session_id: String },
        DevServers { session_id: String }, ExternalImport { project_id: String },
        Hosting, StorageMigration, DiskUsage, ProjectMoves, ProjectClones,
        SpeechModel, Dictation { dictation_id: String },
    }
    pub struct EventEnvelope @part { ? pub request_id: u64, pub topic: Topic, pub event: ServerEvent }
    pub enum ServerEvent @tagged @part {
        TerminalFrame { terminal_id: u64, frame: Box<crate::terminal::TerminalFrame> },
        TerminalDelta { terminal_id: u64, delta: Box<crate::terminal::TerminalDelta> },
        CommandOutputReplaced(Box<crate::terminal::TerminalFrame>),
        CommandOutputDelta(Box<crate::terminal::TerminalDelta>),
        PreviewRequest { request_id: u64, session_id: String, request: crate::PreviewRequest, ? part: crate::PreviewPart },
        PreviewRequestCancelled { request_id: u64 },
        PreviewRenderingReplaced(Vec<crate::PreviewSession>),
        PreviewSessionReplaced(crate::PreviewSession),
        DevServersReplaced(Vec<crate::DevServer>),
        SessionEvent(#[serde(deserialize_with = "crate::wire::record")] StoredEvent),
        SessionStatusReplaced(Box<SessionStatus>),
        SessionUsageChanged { usage: Option<TokenUsage>, context_window: Option<u64> },
        SessionPlanReplaced(SessionPlan),
        ProvidersReplaced(Box<ProvidersStatus>),
        ProviderUsageChanged { provider_usage: HashMap<String, tcode_core::usage::ProviderUsage>, usage_checking: HashSet<String> },
        GitStatusReplaced(GitStatusStatus),
        IndexUpsertSession(Box<SessionMeta>),
        IndexUpsertProject(Project),
        IndexSummaryReplaced(IndexSummary),
        IndexActivitiesChanged { upserts: HashMap<String, SessionActivity>, removed: Vec<String> },
        IndexUnchanged { fingerprint: String, archived_revision: u64 },
        IndexRemoveSession { session_id: String },
        IndexRemoveProject { project_id: String },
        SettingsReplaced(Settings),
        HostingReplaced(Box<crate::HostingState>),
        LastVisitedChanged(HashMap<String, u64>),
        Runtime(RuntimeNotification),
        RewindPrefill { session_id: String, client_id: String, text: String, * attachments: String },
        SessionSnapshot { from: u64, end: u64, #[serde(deserialize_with = "crate::wire::records")] records: Vec<StoredEvent>, total: u64, total_turns: u64, truncated: bool },
        SessionHistoryError(crate::ProtocolError),
        IndexSnapshot(IndexSnapshot),
        ScopeSnapshot { scope: Scope, host_unix_ms: u64, ! view_only: bool, ? home: PathBuf },
        SettingsSnapshot(Settings),
        ExternalImportStatusReplaced { project_id: String, status: Option<ExternalImportStatus> },
        StorageMigrationReplaced(Option<StorageMigration>),
        DiskUsageReplaced(DiskUsageState),
        ProjectMovesReplaced(crate::ProjectMovesState),
        ProjectClonesReplaced(Vec<ProjectClone>),
        SpeechModelReplaced(SpeechModelStatus),
        DictationUpdated(DictationUpdate),
        Unreadable(crate::ProtocolError),
    }
    pub struct SpeechModelStatus { pub state: SpeechModelState, pub size: u64, ? pub error: String }
    pub enum SpeechModelState @copy @snake { Unsupported, Absent, Downloading { done: u64 }, Ready }
    pub enum DictationUpdate @tagged { Hypothesis(String), Phrase(String), Finished, Failed(String) }
    pub enum Scope @tagged @part { Full, Space { space_id: String, space_name: String, projects: Vec<Project>, providers: Vec<ScopedProviderChoice>, policy: crate::SpacePolicy } }
    pub struct ScopedProviderChoice @part { pub provider: ProviderKind, pub profile_id: Option<String>, pub name: String, pub models: Vec<agent::ModelSpec> }
    pub struct ExternalImportStatus { pub run_id: u64, pub state: ExternalImportState }
    pub struct ProjectClone { pub project_id: String, pub url: String, pub root: PathBuf, pub state: ProjectCloneState }
    pub enum ProjectCloneState @tagged { Running { progress: String }, Failed { message: String } }
    pub struct StorageMigration { pub moved: u64, pub total: u64, pub waiting_for_space: bool }
    pub struct DiskUsageState @default { pub last: Option<DiskUsage>, pub measuring: bool }
    pub struct DiskUsage { pub measured_at: u64, pub tcode: TcodeDiskUsage, pub providers: Vec<ProviderDiskUsage> }
    pub struct TcodeDiskUsage { pub dir: String, pub conversations: u64, pub images: u64, pub worktrees: u64, pub other: u64 }
    pub struct ProviderDiskUsage { pub provider: ProviderKind, pub bytes: u64, pub accounts: Vec<AccountDiskUsage> }
    pub struct AccountDiskUsage { pub profile_id: String, pub dirs: Vec<String>, pub bytes: u64, pub parts: Vec<DiskUsagePart> }
    pub struct DiskUsagePart { pub name: String, pub bytes: u64 }
    pub enum ExternalImportState @tagged { Progress { done: usize, total: usize, tool: String }, Finished { imported: usize, skipped: usize, * failed: ImportFailure } }
    pub struct ImportFailure { pub file: PathBuf, pub error: String }
    pub struct ProvidersStatus @part @default {
        pub model_catalogs: HashMap<ProviderKind, Vec<agent::ModelSpec>>,
        pub models_loading: HashMap<ProviderKind, bool>,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")] pub model_errors: HashMap<ProviderKind, String>,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")] pub model_problems: HashMap<ProviderKind, Vec<String>>,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")] pub acp_models: HashMap<String, Vec<agent::ModelSpec>>,
        pub provider_versions: HashMap<ProviderKind, ProviderVersionStatus>,
        pub update_run: Option<ProviderUpdateRun>,
        pub tcode_update: TcodeUpdateStatus,
        pub provider_snapshots: HashMap<String, ProviderSnapshot>,
        pub provider_usage: HashMap<String, tcode_core::usage::ProviderUsage>,
        pub usage_checking: HashSet<String>,
        ? pub usage_scan: crate::UsageScan,
        pub acp_marketplace_items: Vec<AcpMarketplaceItem>,
        pub acp_registry_error: Option<String>,
        pub acp_registry_loaded: bool,
        pub acp_installing: HashSet<String>,
        pub providers_checked_at: Option<u64>,
        pub providers_checking: bool,
        pub secret_names: HashMap<String, HashSet<String>>,
        pub secrets_unreadable: Option<String>,
        ? pub login_shell_unread: String,
        pub plugins: Vec<ProviderPluginCatalog>,
        pub harnesses: Vec<HarnessDescription>,
        * pub tcode_plugins: TcodePluginStatus,
    }
    pub struct TcodePluginStatus { pub id: String, pub on: bool }
    pub struct HarnessDescription {
        pub provider: ProviderKind, pub acp_agent_id: Option<String>, pub binary_name: Option<String>, pub launch_summary: Option<String>,
        pub install_command: Option<String>, pub doctor_command: Option<String>, pub sign_in_command: Option<String>,
        pub config_dir_env: Option<String>, pub default_config_dir: Option<String>, pub endpoint: Option<EndpointDescription>,
        pub toggles: Vec<String>, pub account_login: bool, pub launch_args: bool, pub plugins: PluginsDescription,
        pub home_path: bool, pub mcp_servers: bool, pub native_computer_use: bool, pub native_mcp_config: bool,
        pub permission: Option<HarnessPermission>, pub registry_update: Option<String>,
    }
    pub struct PluginsDescription @default { pub actions: Vec<agent::PluginActionKind>, pub marketplaces: bool, pub scopes: Vec<agent::PluginScope>, pub source_install: bool, pub unmanaged: Option<agent::UnmanagedPluginsKind> }
    pub struct HarnessPermission { pub id: String, pub options: Vec<agent::SelectOption>, pub recommended: Option<String> }
    pub struct EndpointDescription { pub base_url_env: String, pub key_env: String, pub model_env: Option<String>, pub profiles: bool, pub presets: Vec<EndpointPresetDescription> }
    pub struct EndpointPresetDescription { pub name: String, pub base_url: String, pub model: Option<String> }
    pub struct ProviderPluginCatalog {
        pub profile_id: String, pub context_cwd: Option<PathBuf>, pub marketplaces: Vec<agent::ProviderPluginMarketplace>,
        pub marketplace_actions: Vec<agent::MarketplaceAction>, pub entries: Vec<agent::ProviderPluginEntry>, pub errors: Vec<String>,
        pub state: PluginCatalogState, pub loading: bool, pub pending: Vec<String>, pub challenges: Vec<PluginChallenge>,
    }
    pub enum PluginCatalogState @tagged { Fresh, Stale { reason: PluginStaleReason }, Error { message: String } }
    pub enum PluginStaleReason @copy @snake { NotLoaded, ContextChanged, Changed, Stopped }
    pub struct PluginChallenge { pub op_id: RuntimeOperationId, pub profile_id: String, pub entry_id: String, pub kind: PluginChallengeKind, pub native_text: Option<String> }
    pub enum PluginChallengeKind @tagged { AcceptCommand { command: String, sha256: String, mode: Option<String> }, ConfirmDestructive { uninstalls: Vec<String> } }
    pub enum PluginOperationTarget @tagged {
        Plugin { action: agent::PluginActionKind, scope: agent::PluginScope, plugin: String },
        AddMarketplace { source: String }, RemoveMarketplace { name: String },
    }
    pub struct ProviderUpdateRun { pub total: usize, pub completed: usize, pub current: Option<ProviderKind>, pub failed: Vec<ProviderKind> }
    pub struct ProviderUpdateAvailable { pub provider: ProviderKind, pub version: String, pub automatic: bool }
    pub struct ProviderVersionStatus @default { pub installed: Option<String>, pub latest: Option<String>, pub update_available: bool, ? pub latest_error: String, pub checking: bool, pub updating: bool, pub update_command: Option<String>, ? pub update_command_summary: String, pub update_requires_terminal: bool }
    pub struct TcodeUpdateStatus @default { pub current: String, pub latest: Option<String>, pub release_url: Option<String>, pub update_available: bool, ? pub check_error: String, pub checking: bool, ? pub checked_at: u64, pub way: crate::UpdateWay, pub progress: Option<crate::UpdateProgress>, pub download: Option<String> }
    pub struct AcpMarketplaceItem { pub id: String, pub name: String, pub version: String, pub description: String, pub installed: bool, pub installing: bool, pub supported: bool }
    pub struct GitStatusStatus @default { pub status: Option<GitStatus>, ? pub error: String, pub busy: bool }
    pub enum ForkAvailability @copy @snake { Available, Unsupported, Empty, Running }
    pub struct SessionActivity {
        pub working: bool, pub turn_running: bool,
        #[serde(default, skip_serializing_if = "BackgroundActivity::is_idle")] pub background: BackgroundActivity,
        ~ pub unsettled: u32,
        #[serde(default, skip_serializing_if = "ThreadWakes::is_empty")] pub wakes: ThreadWakes,
        pub waiting_for_approval: bool, pub waiting_for_input: bool, * pub asking: SubagentAsking,
        pub settle_blocked: bool, pub failed: bool, pub unread: bool, ? pub last_activity_at: u64,
        pub fork: ForkAvailability, ? pub agent: AgentStatus, ? pub latest_activity: LatestActivity,
        ~ pub held_messages: u32,
    }
    pub struct SubagentAsking { pub item_id: String, pub agent_type: String, pub description: String, pub kind: AskingKind, ? pub run: String }
    pub enum AskingKind @copy @snake { Approval, Question }
    pub struct BackgroundActivity @copy @default { pub tasks: u32, pub agents: u32 }
    pub struct ThreadWakes @default { * pub pull_requests: tcode_core::pull_request::PullRequestKey, ? pub scheduled_at: u64, ~ pub notify: u32, ~ pub harness: u32, ? pub harness_at: u64 }
    pub struct NativeSubagentStatus { pub item_id: String, pub agent_type: String, pub description: String, pub status: agent::ItemStatus, ! pub background: bool, ? pub preview: String, ? pub model: String, ? pub effort: String, ? pub started_at: u64, ? pub ended_at: u64, ? pub run: String, ? pub place: agent::RunPlace, ? pub progress: agent::SubagentProgress }
    pub struct WorkflowRunStatus { pub item_id: String, pub status: agent::ItemStatus, ? pub started_at: u64, ? pub ended_at: u64, pub workflow: agent::Workflow }
    pub struct BackgroundTaskStatus { pub task: agent::BackgroundTask, pub listed: bool, ? pub stopping_since: u64, ! pub ended: bool, ? pub terminal: u64, ? pub label: String }
    pub struct AgentStatus @copy { pub execution: AgentExecution, pub delivery: AgentDelivery, pub report: AgentReport, ? pub run_started_at: u64, ? pub run_completed_at: u64 }
    pub struct SessionPlan @part { pub session_id: String, pub steps: Vec<PlanStep>, ? pub explanation: String }
    pub struct SessionStatus @part {
        pub session_id: String, pub title: String, pub cwd: PathBuf, pub attachments_dir: PathBuf,
        pub provider: ProviderKind, pub requested_model: Option<String>, pub requested_profile_id: Option<String>,
        pub acp_agent_id: Option<String>, ? pub collaboration_id: String, pub project_id: Option<String>,
        pub queued_messages: Vec<QueuedMessageStatus>, * pub background_tasks: BackgroundTaskStatus, * pub scheduled_wakes: agent::ScheduledWake,
        * pub native_subagents: NativeSubagentStatus, * pub workflow_runs: WorkflowRunStatus,
        pub review_comment_drafts: Vec<ReviewComment>,
        pub terminals: Vec<TerminalStatus>, * pub command_terminals: TerminalStatus, pub active_terminal_id: Option<u64>,
        pub terminal_splits: Vec<TerminalSplitStatus>, pub terminal_contexts: Vec<TerminalContextStatus>,
        pub terminal_open: bool, pub terminal_height: f32, pub delivery_in_flight: Option<u64>,
        pub activity: SessionActivity, ! pub preparing_turn: bool, pub stopping: bool,
        ? pub stopping_since: u64, ? pub turn_retry: agent::TurnRetry, ? pub goal: agent::Goal, ? pub prompt_suggestion: String,
        ? pub goal_control: agent::GoalControl, ! pub manual_compaction: bool, ! pub side_questions: bool,
        ! pub harness_option_labels: bool, ? pub background_control: agent::BackgroundControl,
        ? pub rewind: RewindStatus, ? pub fork_at: ForkStatus, ! pub queue_held: bool,
        pub checkout_blocked: bool, pub conversation_read_only: bool, pub terminal_limit_reached: bool,
        pub terminal_split_available: bool, pub usage: Option<TokenUsage>, pub context_window: Option<u64>,
        pub running_turn: Option<RunningTurn>, pub pending_approvals: Vec<ApprovalRequest>,
        pub pending_user_input: Option<PendingUserInput>, * pub child_requests: ChildRequests,
        #[serde(rename = "supports_steering")] pub steering_supported: bool,
        pub provider_option_descriptors: Vec<OptionDescriptor>, pub provider_option_selections: Vec<OptionSelection>,
        * pub provider_option_unconfirmed: String, pub provider_option_requested_selections: Vec<OptionSelection>,
        ? pub running_model: String, ! pub model_unconfirmed: bool, pub provider_commands: Vec<ProviderCommand>,
        pub git_branch: Option<String>, pub branches: Vec<String>, pub draft: bool, pub draft_workspace: WorkspaceMode,
        pub worktree: Option<WorktreeInfo>, pub preparing_worktree: bool, pub relay_confirmation: Option<(String, String)>,
        pub model_pending_restart: bool, pub options_pending_restart: bool,
        ? pub injected_tools: InjectedTools, ? pub control: ControlStatus, ? pub dual: DualStatus,
    }
    pub struct DualStatus { pub role: DualRole, pub lead: DualSeat, pub executor: DualSeat }
    pub struct DualSeat { pub provider: ProviderKind, ? pub profile_id: String, ? pub model: String, ? pub effort: String }
    pub struct ChildRequests @part { pub child_id: String, * pub approvals: ApprovalRequest, ? pub user_input: PendingUserInput }
    pub struct ForkStatus @copy { ! pub blocked: bool, ! pub left_only: bool }
    pub struct RewindStatus { pub modes: Vec<RewindMode>, pub first_turn_conversation: bool, pub steer_targets: bool, pub later_history: agent::LaterHistory, pub preview: agent::RewindPreviewKind, pub restores_command_edits: bool, ? pub last_hand_over: usize, ? pub blocked: RewindBlocked, ? pub pending: PendingRewind }
    pub enum RewindBlocked @copy @snake { InProgress, Delivering }
    pub struct PendingRewind { pub checkpoint_id: String, pub mode: RewindMode, ! pub undo: bool }
    pub struct ControlStatus { pub self_settle: Option<tcode_core::control::SelfSettleGrant>, pub tools_offered: bool }
    pub struct InjectedTools { pub tools: Vec<(String, String)>, pub servers: Vec<InjectedServer>, pub attached: bool, pub instructions: Vec<InjectedInstructions> }
    pub struct InjectedServer { pub name: String, pub tools: usize }
    pub struct InjectedInstructions { pub channel: InjectedChannel, pub text: String }
    pub enum InjectedChannel @snake { Linking(agent::InstructionChannel), Collaboration(agent::InstructionChannel), McpServer(String), DeveloperInstructions }
    pub struct TerminalStatus { pub id: u64, pub title: String, pub exited: bool, ? pub command: String, ? pub exit_code: i32, ! pub used_by_model: bool }
    pub struct TerminalSplitStatus @copy { pub first: u64, pub second: u64, pub direction: TerminalSplitDirection }
    pub struct TerminalContextStatus { pub id: u64, pub terminal_label: String, pub line_start: usize, pub line_end: usize, pub text: String }
    pub struct QueuedMessageStatus { pub id: u64, pub editable: bool, ? pub delivery_key: String, pub text: String, pub fire_at_unix_secs: Option<u64>, ! pub space_held: bool, ? pub origin: MessageOrigin, ? pub sender: ThreadRef, ? pub message_id: String, ? pub pending: QueuedPending, * pub attachments: String }
    pub enum QueuedPending @copy @snake { Joining, AfterTurn, Unsupported }
    pub struct IndexSnapshot @part { #[serde(flatten)] pub summary: IndexSummary, pub sessions: Vec<SessionMeta>, pub projects: Vec<Project> }
    pub struct IndexSummary @default { pub activity: HashMap<String, SessionActivity>, pub title_generating: HashSet<String>, pub archived_counts: HashMap<String, usize>, pub settled_counts: HashMap<String, usize>, pub outside_updated_at: HashMap<String, u64>, pub worktree_shared: HashSet<String>, pub archived_revision: u64 }
    pub struct SessionPage @part @default { pub sessions: Vec<SessionMeta>, pub activity: HashMap<String, SessionActivity>, pub worktree_shared: HashSet<String> }
    pub struct SettledScope @default @hash { ? pub project_id: String, * pub except_projects: String }
    pub struct SettledCursor { pub at: u64, pub id: String }
    pub struct ArchivedSessions @part { pub sessions: Vec<SessionMeta>, pub worktree_shared: HashSet<String>, pub revision: u64 }
    pub enum RuntimeNotification @tagged { Error(RuntimeError), Notice(RuntimeNotice), Toast(RuntimeToast), Effect(RuntimeEffect) }
    pub enum RuntimeEffect @tagged { ApplyLocale { language: Option<String> }, CopyToClipboard { text: String } }
    pub struct RuntimeOperationId(pub u64) @copy @hash;
    pub struct GitActionRequest { pub session_id: String, pub action: GitAction, pub message: Option<String>, pub included: Option<Vec<String>>, pub feature_branch: Option<String> }
    pub enum MergeWorktreeFailure @copy @snake { Missing, DirtyWorktree, DestinationDetached, DirtyDestination, DivergedConflict, Git }
    pub enum RuntimeToast @tagged {
        PullRequestWatch { session_id: String, number: u64, notice: tcode_core::pull_request_watch::WatchNotice },
        PullRequestStack { session_id: String, target: tcode_core::pull_request::PullRequestKey, stack: u64, layers: Vec<u64>, base: String, result: crate::PullRequestActionResult, late: bool },
        ProviderUpdatesAvailable { updates: Vec<ProviderUpdateAvailable> },
        ProviderUpdateStarted { operation: RuntimeOperationId, run: ProviderUpdateRun },
        ProviderUpdateProgress { operation: RuntimeOperationId, run: ProviderUpdateRun },
        ProviderUpdateFinished { operation: RuntimeOperationId, run: ProviderUpdateRun },
        ProviderUpdateCancelled { operation: RuntimeOperationId, run: ProviderUpdateRun },
        GitBusy,
        GitStarted { operation: RuntimeOperationId, action: GitAction },
        GitSucceeded { operation: RuntimeOperationId, action: GitAction },
        GitFailed { operation: RuntimeOperationId, detail: String, retry: GitActionRequest },
        CommitMessageGenerated { message: String },
        CommitMessageFailed { detail: String },
        AcpInstallStarted { operation: RuntimeOperationId, id: String, name: String },
        AcpInstallSucceeded { operation: RuntimeOperationId, name: String },
        AcpInstallFailed { operation: RuntimeOperationId, name: String, detail: String },
        AcpInstallCancelled { operation: RuntimeOperationId, name: String },
        PluginOperationStarted { operation: RuntimeOperationId, profile_id: String, target: PluginOperationTarget },
        PluginOperationSucceeded { operation: RuntimeOperationId, profile_id: String, target: PluginOperationTarget },
        PluginOperationFailed { operation: RuntimeOperationId, profile_id: String, target: PluginOperationTarget, detail: String },
        PluginOperationCancelled { operation: RuntimeOperationId, profile_id: String, target: PluginOperationTarget },
        UsageResetStarted { operation: RuntimeOperationId, profile_id: String },
        UsageResetFinished { operation: RuntimeOperationId, profile_id: String, outcome: tcode_core::usage::UsageResetOutcome },
        UsageResetFailed { operation: RuntimeOperationId, profile_id: String, detail: String },
    }
    pub struct LeftOrphan { pub path: PathBuf, pub error: String }
    pub enum RuntimeError @tagged {
        External(String), PersistSettings { error: String }, SettingsUnreadable { error: String },
        FileUnreadable { error: String }, McpUnavailable { error: String }, TerminalStart { error: String },
        TerminalRestart { error: String }, PersistProject { error: String }, WorktreeRemove { error: String },
        OrphanSweepSkipped { error: String }, OrphansLeft { left: Vec<LeftOrphan> }, MoveLeftBehind { error: String },
        DeleteSession { error: String }, DeleteProject { error: String }, PersistEvent { error: String },
        WorktreeAdd { error: String }, PersistSession { error: String }, TitleGenerationFailed, TitleGenerationEmpty,
        TitleAttachmentUnreadable { path: PathBuf, error: String }, ProcessGone, SteerUnsupported { agent: String },
        DirtyTree, ProviderStart { harness: String, error: String }, ProviderBatchLineBreak { program: PathBuf },
        WorkingDirectoryMissing { session_id: String, project_id: Option<String>, cwd: PathBuf },
        ProviderClosed { harness: String, reason: Option<String> }, PersistSessionIndex { error: String },
        ProviderMessage(String), ProfileConfig { error: String },
    }
    pub enum RuntimeNotice @tagged {
        UsageLimitReached { harness: String }, TcodeUpdateAvailable { version: String }, SwitchedBranch { branch: String },
        WorktreeSeeded { copied_files: usize, skipped: Vec<String> }, WorktreeMergedFastForward, WorktreeMergedCommit,
        WorktreeMergeFailed { reason: MergeWorktreeFailure, detail: Option<String> },
    }
    pub enum NoticeSeverity @copy @plain { Success, Warning }
}

impl TcodeDiskUsage {
    pub fn total(&self) -> u64 {
        self.conversations + self.images + self.worktrees + self.other
    }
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

impl SessionActivity {
    pub fn at_work(&self) -> bool {
        self.working || self.background.tasks > 0
    }

    fn unfinished(&self) -> bool {
        self.working || !self.background.is_idle() || !self.wakes.is_empty()
    }

    pub fn attention(
        meta: &SessionMeta,
        activity: Option<&Self>,
        unread: bool,
    ) -> tcode_core::thread_sort::Attention {
        use tcode_core::thread_sort::Attention;
        match activity {
            Some(activity) if activity.waiting_for_approval || activity.waiting_for_input => {
                Attention::Waiting
            }
            _ if activity.is_some_and(Self::unfinished) || meta.agents_elsewhere() > 0 => {
                Attention::Working
            }
            _ if unread => Attention::Unread,
            _ => Attention::Idle,
        }
    }
}

impl BackgroundActivity {
    pub fn is_idle(&self) -> bool {
        self.tasks == 0 && self.agents == 0
    }

    pub fn count(&self) -> u32 {
        self.tasks + self.agents
    }
}

impl ThreadWakes {
    pub fn is_empty(&self) -> bool {
        self.pull_requests.is_empty()
            && self.scheduled_at.is_none()
            && self.notify == 0
            && self.harness == 0
    }
}

impl RewindStatus {
    pub fn offers(&self, mode: RewindMode, turn: usize, steer: bool) -> bool {
        self.modes.contains(&mode)
            && (!steer || (self.steer_targets && mode == RewindMode::Conversation))
            && (turn > 0 || steer || self.first_turn_conversation || !mode.includes_conversation())
            && (!self.undoes_hand_over(turn, steer) || (!steer && mode == RewindMode::Conversation))
    }

    pub fn undoes_hand_over(&self, turn: usize, steer: bool) -> bool {
        self.last_hand_over
            .is_some_and(|opened| turn < opened || (turn == opened && !steer))
    }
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

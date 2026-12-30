use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agent::{
    AgentError, AgentEvent, ApprovalDecision, Attachment, CatalogRefresh, ItemContent, ItemStatus,
    LaunchEnv, ModelSpec, OptionDescriptor, OptionDescriptors, OptionSelection, ProviderCommand,
    ProviderKind, RewindMode, SessionCommand, SessionHandle, SessionOptions, ThreadItem,
    TurnOptions, TurnStatus, list_models, permission_control,
};
use base64::Engine as _;
use serde::Serialize;

use crate::host::{HostCx, HostEvent, HostTask};
use crate::terminal::{
    TerminalContext, TerminalProjection, TerminalRegistry, TerminalSplit, TerminalWorkspace,
};
use tcode_core::acp::{AcpAgentPatch, InstalledAcpAgent as InstalledAgent};
use tcode_core::control::Reach;
use tcode_core::git::{GitAction, GitStatus, build_commit_prompt};
use tcode_core::project::{
    PendingRelay, Project, SessionMeta, SettledOverride, TitleOrigin, WorktreeInfo,
    WorktreeSharing, descendant_session_ids, project_name_from_root, rebase_path,
};
use tcode_core::provider_status::ProviderSnapshot;
use tcode_core::relay::{
    RELAY_TRANSCRIPT_MAX_CHARS, assemble_relay_prompt, has_meaningful_history,
    render_relay_transcript,
};
use tcode_core::session::{
    Author, DeliveryHow, EntryContent, MessageDelivery, MessageOrigin, ReviewComment, StoredEvent,
    ThreadRef, Timeline, append_review_comments_to_prompt,
};
use tcode_core::settings::{
    ChildApprovalMode, EnvVar, FavoriteModel, ProfileSettingsPatch, ProviderProfile,
    ProviderSettings, ResolvedProfile, Settings,
};
use tcode_core::ui::{
    ConversationDestination, MAX_TERMINALS_PER_SESSION, TerminalSplitDirection, WorkspaceMode,
};
use tcode_protocol::{
    AcpMarketplaceItem, ArchivedSessions, EventEnvelope, ExternalHistory, ExternalImportState,
    ExternalImportStatus, ExternalThread, ForkAvailability, GitActionRequest, GitStatusStatus,
    ImportFailure, IndexSnapshot, IndexSummary, MergeWorktreeFailure, ProtocolError,
    ProviderVersionStatus as ProtocolProviderVersionStatus, ProvidersStatus, QueryResponse,
    QueuedMessageStatus, RuntimeEffect, RuntimeError, RuntimeNotice,
    RuntimeNotification as RuntimeEvent, RuntimeOperationId, RuntimeToast, ServerEvent,
    SessionActivity, SessionContentHits, SessionPlan, SessionStatus, TcodeUpdateStatus,
    TerminalStatus, ThreadExportFormat, Topic,
};
use tcode_services::acp_registry::{
    Registry, RegistryAgent, cached, install, load, platform_key, resolve_recipe, uninstall,
    visible_agents,
};
use tcode_services::export;
#[cfg(test)]
use tcode_services::git::run_git;
use tcode_services::git::{
    CheckoutError, checkout_if_clean, commit_diff_context, list_git_branches, perform_action,
    read_git_branch, read_status, run_claude_headless,
};
use tcode_services::import::{
    ExternalRoots, ImportOutcome, existing_external_ids, import_thread, scan_recent_dirs,
};
use tcode_services::provider_probe::{probe_provider, run_capture_env};
use tcode_services::session_search::SessionSearch;
use tcode_services::settings::SettingsStore;
use tcode_services::store::{CommandsCacheKey, SessionStore};
use tcode_services::user_files;
use tcode_services::version_check::provider_updates::{
    self, CheckInput as ProviderCheckInput, Installation,
};
use tcode_services::version_check::{self as app_releases, ReleaseFeed};
use tcode_services::workspace::list_workspace;
use tcode_services::worktree::{
    MergeBackError, MergeBackOutcome, cleanup_orphans, merge_back, provision,
    remove as remove_git_worktree, within_repository_worktree,
};

const TITLE_MAX_CHARS: usize = 40;
const TITLE_SOURCE_MAX_CHARS: usize = 8_000;
const RESIDENT_IDLE_GRACE: Duration = Duration::from_secs(60 * 60);
const MAX_IDLE_RESIDENTS: usize = 16;
const MAX_IDLE_REPLAY_RESIDENTS: usize = 4;
const MAX_IDLE_REPLAY_BYTES: usize = 32 * 1024 * 1024;

#[cfg(test)]
use provider_execution::ProviderLaunchFuture;
pub use provider_execution::ProviderLauncher;
use provider_execution::{ProviderCommands, ProviderExecutions};
mod provider_execution;

#[cfg(any(test, feature = "test-support"))]
pub struct ScriptedProvider {
    pub launcher: ProviderLauncher,
    pub commands: smol::channel::Receiver<SessionCommand>,
    pub events: smol::channel::Sender<AgentEvent>,
    pub launches: smol::channel::Receiver<SessionOptions>,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Default)]
pub struct Scripts(Arc<std::sync::Mutex<Option<ProviderLauncher>>>);

#[cfg(any(test, feature = "test-support"))]
impl Scripts {
    pub fn launcher(&self) -> ProviderLauncher {
        let scripts = self.0.clone();
        ProviderLauncher(Arc::new(move |provider, options| {
            match scripts.lock().unwrap().clone() {
                Some(script) => (script.0)(provider, options),
                None => Box::pin(async {
                    Err(AgentError::Protocol("no provider is scripted yet".into()))
                }),
            }
        }))
    }

    pub fn script(&self, provider: ProviderKind) -> ScriptedProvider {
        let scripted = scripted_provider(provider);
        *self.0.lock().unwrap() = Some(scripted.launcher.clone());
        scripted
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn scripted_provider(provider: ProviderKind) -> ScriptedProvider {
    let (commands_tx, commands) = smol::channel::unbounded();
    let (events, events_rx) = smol::channel::unbounded();
    let (launches_tx, launches) = smol::channel::unbounded();
    let launcher = ProviderLauncher(Arc::new(move |requested, options| {
        let _ = launches_tx.try_send(options);
        let commands = commands_tx.clone();
        let events = events_rx.clone();
        Box::pin(async move {
            if requested != provider {
                return Err(AgentError::Protocol(format!(
                    "scripted provider expected {provider:?}, got {requested:?}"
                )));
            }
            Ok(SessionHandle {
                provider,
                commands,
                events,
                started_anew: false,
            })
        })
    }));
    ScriptedProvider {
        launcher,
        commands,
        events,
        launches,
    }
}

fn normalize_terminal_context_text(text: &str) -> String {
    text.replace("\r\n", "\n").trim_matches('\n').to_string()
}

fn append_terminal_contexts_to_prompt(prompt: &str, contexts: &[TerminalContext]) -> String {
    let prompt = prompt.trim();
    let mut lines = Vec::new();
    for context in contexts {
        let text = normalize_terminal_context_text(&context.text);
        if text.is_empty() || context.terminal_label.trim().is_empty() {
            continue;
        }
        let range = if context.line_start == context.line_end {
            format!("line {}", context.line_start)
        } else {
            format!("lines {}-{}", context.line_start, context.line_end)
        };
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(format!("- {} {}:", context.terminal_label.trim(), range));
        lines.extend(
            text.lines()
                .enumerate()
                .map(|(index, line)| format!("  {} | {}", context.line_start + index, line)),
        );
    }
    if lines.is_empty() {
        return prompt.to_string();
    }
    let block = format!(
        "<terminal_context>\n{}\n</terminal_context>",
        lines.join("\n")
    );
    if prompt.is_empty() {
        block
    } else {
        format!("{prompt}\n\n{block}")
    }
}

#[derive(Debug, Clone, Copy)]
enum TimelineLoadTarget {
    Active { mark_idle: bool },
    Background,
}

#[derive(Debug, Clone, Copy)]
struct TimelineLoad {
    generation: u64,
    target: TimelineLoadTarget,
}

impl TimelineLoad {
    fn mark_idle(&self) -> bool {
        match self.target {
            TimelineLoadTarget::Active { mark_idle } => mark_idle,
            TimelineLoadTarget::Background => true,
        }
    }
}

#[derive(Debug)]
enum TerminalSpawnAction {
    Open,
    Restart {
        terminal_id: Option<u64>,
    },
    New,
    Split {
        first: u64,
        direction: TerminalSplitDirection,
    },
    Model {
        run: Option<tcode_plugins::terminal::ModelRun>,
        space: Option<String>,
        reach: Reach,
        reply: async_channel::Sender<Result<String, String>>,
    },
}

mod acp;
mod active_session;
mod approvals;
mod authorization;
mod background;
mod clones;
mod collaborations;
mod command_output;
mod command_validation;
mod control;
mod cut_off;
mod dev_servers;
mod disk_usage;
mod dual;
mod events;
mod git;
mod harness_worktrees;
mod history;
mod original;
mod storage_pass;
mod usage;
use history::{Hydration, SessionLog};
mod fork;
mod lifecycle;
pub(crate) mod machines;
mod options;
mod orchestrate;
mod plugins;
pub(crate) use plugins::plugin_command_op;
mod preview;
mod providers;
mod pull_request_stacks;
mod pull_request_watch;
mod pull_requests;
mod reach;
mod revisioned;
mod rewind;
mod self_update;
pub use rewind::RewindAt;
mod send;
mod session_index;
mod sessions;
mod settlement;
mod snapshots;
mod source_control;
mod space_policy;
mod speech;
pub use speech::SpeechHost;
mod store_write;
mod subagents;
mod tcode_plugins;
pub use tcode_plugins::PluginSlot;
pub(crate) use tcode_plugins::mount_all;
mod terminals;

#[cfg(test)]
mod test_support;
#[cfg(test)]
pub(crate) use test_support::{
    McpClient, extract, next_command, next_command_blocking, parse_mcp_reply,
};
#[cfg(test)]
mod tests;

pub use active_session::{ActiveSession, QueuedMessage};
use active_session::{
    PendingSteer, ReportHandover, Runtime, SendRouting, attachment_paths, conversation_destination,
};
use orchestrate::McpWiring;
pub use providers::NewEndpointProfile;
pub use providers::ProviderCatalog;
use providers::{
    McpServers, computer_use_attaches, effort_selection, named, normalized_selections,
    provider_secret_names, session_options,
};
pub use revisioned::{Revisioned, RevisionedMap};
pub(crate) use self_update::UpdateAsker;
pub use self_update::{Binary, SelfUpdateHost, update_way};
pub use session_index::SessionIndex;
pub use sessions::ResidentSessions;
pub(crate) use snapshots::DomainDiff;
use store_write::{StoreWrite, StoreWriteFailure, StoreWriter};

#[derive(Debug, Clone, Default)]
pub struct ProviderVersionState {
    revision: u64,
    pub installed: Option<String>,
    pub latest: Option<String>,
    pub update_available: bool,
    pub latest_error: Option<String>,
    announced: Option<String>,
    pub checking: bool,
    pub updating: bool,
    pub installation: Option<Installation>,
}

pub struct AppState {
    store: SessionStore,
    user_directories: user_files::UserDirectories,
    settings_store: SettingsStore,
    forge: Arc<dyn tcode_services::forge::Forge>,
    releases: Arc<ReleaseFeed>,
    self_update: self_update::SelfUpdate,
    speech: speech::Speech,
    host_generation: u64,
    pull_requests: pull_requests::PullRequestRuntime,
    pull_request_watches: pull_request_watch::WatchRuntime,
    store_writes: smol::channel::Sender<StoreWrite>,
    store_write_receiver: Option<smol::channel::Receiver<StoreWrite>>,
    store_write_failures: smol::channel::Sender<StoreWriteFailure>,
    store_write_failure_receiver: Option<smol::channel::Receiver<StoreWriteFailure>>,
    store_writer: Option<std::thread::JoinHandle<()>>,
    store_failed: bool,
    settings_unreadable: Option<UnreadableFile>,
    pub sessions: SessionIndex,
    archived_revision: u64,
    activity_pending: VecDeque<String>,
    activity_priority: VecDeque<String>,
    activity_queued: HashSet<String>,
    activity_in_flight: HashSet<String>,
    activity_deferred: HashSet<String>,
    activity_backfill_started: Option<Instant>,
    settlement_deadlines: HashMap<String, u64>,
    settlement_timer: Option<(u64, HostTask<()>)>,
    decision_revisions: HashMap<String, u64>,
    thread_activity: Revisioned<HashMap<String, tcode_core::settlement::ThreadActivity>>,
    space_scopes: HashMap<String, BTreeSet<String>>,
    space_policies: HashMap<String, tcode_protocol::SpacePolicy>,
    space_policy_revisions: HashMap<String, u64>,
    machine_link: Option<tcode_client::machines::MachineLink>,
    moves: machines::moves::Moves,
    machine_work: machines::MachineWork,
    space_archives_revision: Option<u64>,
    space_archives: HashMap<String, ArchivedSessions>,
    space_archive_revisions: HashMap<String, u64>,
    decision_authors: HashMap<(String, String), Author>,
    pub projects: Vec<Project>,
    pub residents: ResidentSessions,
    terminal_workspaces: HashMap<ConversationDestination, TerminalWorkspace>,
    terminal_registry: TerminalRegistry,
    terminal_projections: HashMap<u64, TerminalProjection>,
    command_output_feeds: HashMap<Topic, command_output::CommandOutputFeed>,
    next_command_output_feed: u64,
    previews: preview::Previews,
    dev_servers: dev_servers::DevServerReads,
    rewind_requests: HashMap<String, rewind::RewindRequest>,
    rewind_previews: HashMap<String, Vec<rewind::PreviewRequest>>,
    native_subagent_sessions: HashMap<(String, String), String>,
    native_subagent_turns: HashMap<String, bool>,
    native_subagent_streams: HashMap<(String, String), String>,
    pub settings: Settings,
    collaboration_templates: tcode_core::collaboration::Templates,
    executions: ProviderExecutions,
    pub providers: Revisioned<ProviderCatalog>,
    next_terminal_spawn_id: u64,
    pending_terminal_spawns: HashMap<String, HashMap<u64, TerminalSpawnAction>>,
    next_start_generation: u64,
    scheduler_generation: u64,
    ai_title_generation_enabled: bool,
    title_generating: Revisioned<HashMap<String, events::TitleGeneration>>,
    provider_launcher: ProviderLauncher,
    pub acp_registry: Revisioned<Option<Registry>>,
    pub acp_registry_loading: bool,
    pub acp_registry_error: Option<String>,
    pub(crate) acp_installing: HashMap<String, acp::AcpInstall>,
    plugin_catalogs: Revisioned<HashMap<plugins::CatalogKey, plugins::PluginCatalog>>,
    mcp: McpWiring,
    usage_limits_told: HashMap<String, u64>,
    control: control::ControlState,
    callback_approval_requests: HashSet<(String, String)>,
    callback_user_input_requests: HashSet<(String, String)>,
    approvals: Revisioned<HashMap<String, Vec<agent::ApprovalRequest>>>,
    pub git_status: HashMap<String, Result<GitStatus, String>>,
    pub git_busy: HashSet<String>,
    next_operation_id: u64,
    git_status_generation: HashMap<String, u64>,
    timeline_load_generations: HashMap<String, u64>,
    timeline_loads: HashMap<String, Vec<smol::channel::Sender<()>>>,
    subscriptions: HashSet<Topic>,
    event_records: HashMap<String, SessionLog>,
    log_hydrations: HashMap<String, Hydration>,
    storage_pass: Option<storage_pass::StoragePassRun>,
    storage_migration: Option<tcode_protocol::StorageMigration>,
    disk_usage: tcode_protocol::DiskUsageState,
    deleted_drafts: Vec<SessionMeta>,
    review_comment_drafts: HashMap<String, Vec<ReviewComment>>,
    pending_relaunch: Option<tcode_services::relaunch::RelaunchMarker>,
    external_imports: HashMap<String, ExternalImportStatus>,
    next_import_run_id: u64,
    clones: Vec<clones::CloneRun>,
    session_search: Arc<SessionSearch>,
    suspension: Option<cut_off::Suspension>,
    stored_queues: HashMap<String, Vec<tcode_core::session::StoredQueuedMessage>>,
}

pub(super) struct UnreadableFile {
    error: String,
    reported: bool,
}

impl UnreadableFile {
    pub(super) fn read<T: Default>(read: std::io::Result<T>) -> (T, Option<Self>) {
        match read {
            Ok(value) => (value, None),
            Err(error) => {
                log::error!("running without an unreadable file: {error}");
                let unreadable = Self {
                    error: error.to_string(),
                    reported: false,
                };
                (T::default(), Some(unreadable))
            }
        }
    }

    pub(super) fn first_refusal(&mut self) -> Option<String> {
        (!std::mem::replace(&mut self.reported, true)).then(|| self.error.clone())
    }

    pub(super) fn refusal(&mut self) -> String {
        self.reported = true;
        self.error.clone()
    }
}

fn emit_runtime(cx: &mut HostCx, event: RuntimeEvent) {
    cx.emit(HostEvent::Runtime(event));
}

pub(super) trait SessionMetaExt {
    fn effective_profile_id(&self) -> &str;
    fn upsert_option(&mut self, id: String, value: serde_json::Value);
    fn owned_worktree_paths(&self) -> Vec<PathBuf>;
}

impl SessionMetaExt for SessionMeta {
    fn effective_profile_id(&self) -> &str {
        self.profile_id
            .as_deref()
            .unwrap_or_else(|| Settings::builtin_profile_id(self.provider))
    }

    fn upsert_option(&mut self, id: String, value: serde_json::Value) {
        self.option_selections.retain(|s| s.id != id);
        self.option_selections.push(OptionSelection { id, value });
    }

    fn owned_worktree_paths(&self) -> Vec<PathBuf> {
        self.worktree
            .as_ref()
            .map(|_| self.cwd.clone())
            .into_iter()
            .chain(self.other_worktrees.iter().map(|owned| owned.path.clone()))
            .collect()
    }
}

fn permission_relaunch_marker(
    marker: Option<tcode_services::relaunch::RelaunchMarker>,
    permissions: computer_use_mcp::permissions::PermissionStatus,
) -> Option<tcode_services::relaunch::RelaunchMarker> {
    marker.filter(|marker| marker.reopen_settings != "computer_use" || permissions.screen_recording)
}

impl AppState {
    pub fn new(store: SessionStore) -> std::io::Result<Self> {
        Self::with_ai_titles(store, false, user_files::UserDirectories::default())
    }

    pub(crate) fn with_ai_titles(
        store: SessionStore,
        ai_title_generation_enabled: bool,
        user_directories: user_files::UserDirectories,
    ) -> std::io::Result<Self> {
        store.open()?;
        let file = store.read_file()?;
        let (mut drafts, mut sessions): (Vec<_>, Vec<_>) = file
            .sessions
            .into_iter()
            .partition(|meta| meta.draft_text.is_some());
        for meta in drafts.iter_mut().chain(&mut sessions) {
            acp::adopt_stored_acp_model(meta);
        }
        sessions.sort_by_key(|b| std::cmp::Reverse(b.updated_at));
        let mut projects = file.projects;
        let scratch_root = user_directories.scratch_root().ok();
        for project in &mut projects {
            project.quick_chat = scratch_root.as_ref() == Some(&project.root);
        }
        let settings_store = SettingsStore::new(store.root().clone());
        let (settings, settings_unreadable) = UnreadableFile::read(settings_store.try_load());
        tcode_services::proxy::configure(settings.network_proxy());
        let (control_activity, activity_unreadable) =
            UnreadableFile::read(settings_store.load_control_activity());
        let environment = std::env::vars_os().filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?))
        });
        let forge = tcode_services::forge::connect(settings_store.clone(), environment);
        forge.configure(settings.source_control.hosts.clone());
        let releases = Arc::new(ReleaseFeed::new(tcode_services::github::GitHubApi::host(
            tcode_services::github::Credentials::new(settings_store.clone(), []),
        )));
        let provider_secret_names = provider_secret_names(&settings, &settings_store);
        computer_use_mcp::config::set(settings.computer_use.clone());
        let pending_relaunch = permission_relaunch_marker(
            tcode_services::relaunch::take(store.root()),
            computer_use_mcp::permissions::check(),
        );
        let mut model_catalogs = HashMap::new();
        for provider in ProviderKind::NATIVE {
            let cached = store.load_models(provider);
            if !cached.is_empty() {
                model_catalogs.insert(provider, cached);
            }
        }
        let acp_catalogs: HashMap<_, _> = settings
            .acp_agents
            .keys()
            .filter_map(|id| Some((id.clone(), store.load_acp_catalog(id)?)))
            .collect();
        log::info!(
            "loaded {} stored session(s) in {} project(s) from {}",
            sessions.len(),
            projects.len(),
            store.root().display()
        );
        let thread_activity = store.load_thread_activity()?;
        let stored_queues = store.load_queued_messages()?;
        let missing_turn_indices: HashSet<_> =
            store.threads_without_turn_index()?.into_iter().collect();
        let activity_pending: VecDeque<_> = sessions
            .iter()
            .filter(|meta| {
                !thread_activity.contains_key(&meta.id) || missing_turn_indices.contains(&meta.id)
            })
            .map(|meta| meta.id.clone())
            .collect();
        log::info!(
            "thread activity: {} rows loaded, {} threads to backfill activity or turn index",
            thread_activity.len(),
            activity_pending.len()
        );
        let (store_writes, store_write_receiver) = smol::channel::unbounded();
        let (store_write_failures, store_write_failure_receiver) = smol::channel::unbounded();
        let session_search = Arc::new(SessionSearch::new(store.clone()));
        let collaboration_templates = tcode_services::collaboration_templates::stored(store.root());
        macro_rules! app_state {
            ([$($f:ident : $v:expr;)*] [$($z:ident)*]) => {
                Self { $($f: $v,)* $($z: Default::default(),)* }
            };
        }
        let mut state = app_state! {
            [
                store: store;
                user_directories: user_directories;
                settings_store: settings_store;
                forge: forge.clone();
                releases: releases;
                pull_requests: pull_requests::PullRequestRuntime::new(forge.clone());
                pull_request_watches: pull_request_watch::WatchRuntime::new(forge);
                store_writes: store_writes;
                store_write_receiver: Some(store_write_receiver);
                store_write_failures: store_write_failures;
                store_write_failure_receiver: Some(store_write_failure_receiver);
                settings_unreadable: settings_unreadable;
                sessions: sessions.into();
                projects: projects;
                activity_backfill_started: (!activity_pending.is_empty()).then(Instant::now);
                activity_queued: activity_pending.iter().cloned().collect();
                activity_pending: activity_pending;
                thread_activity: thread_activity.into();
                settings: settings;
                collaboration_templates: collaboration_templates;
                providers: ProviderCatalog::new(model_catalogs, acp_catalogs, provider_secret_names).into();
                ai_title_generation_enabled: ai_title_generation_enabled;
                control: control::ControlState::new(control_activity, activity_unreadable);
                next_operation_id: 1;
                pending_relaunch: pending_relaunch;
                next_import_run_id: 1;
                session_search: session_search;
                stored_queues: stored_queues;
            ]
            [
                host_generation store_writer store_failed archived_revision activity_priority
                activity_in_flight activity_deferred settlement_deadlines settlement_timer
                decision_revisions space_scopes space_policies space_policy_revisions machine_link
                moves machine_work space_archives_revision space_archives space_archive_revisions
                decision_authors residents terminal_workspaces terminal_registry self_update speech
                terminal_projections command_output_feeds next_command_output_feed previews
                dev_servers rewind_requests rewind_previews native_subagent_sessions
                native_subagent_turns native_subagent_streams next_terminal_spawn_id
                pending_terminal_spawns next_start_generation scheduler_generation title_generating
                provider_launcher executions acp_registry acp_registry_loading acp_registry_error
                acp_installing plugin_catalogs mcp usage_limits_told callback_approval_requests
                callback_user_input_requests approvals git_status git_busy git_status_generation
                timeline_load_generations timeline_loads subscriptions event_records log_hydrations
                storage_pass storage_migration disk_usage deleted_drafts review_comment_drafts
                external_imports clones suspension
            ]
        };
        for meta in drafts {
            state
                .thread_activity
                .insert(meta.id.clone(), Default::default());
            let commands = state.cached_provider_commands_for(&meta);
            let mut draft = ActiveSession::new(meta, true, commands);
            state.seed_acp_session(&mut draft);
            state.residents.park(draft);
        }
        Ok(state)
    }

    pub(crate) fn set_provider_launcher(&mut self, launcher: ProviderLauncher) {
        self.provider_launcher = launcher;
    }

    fn start_store_writer(&mut self, cx: &mut HostCx) {
        if let Some(writes) = self.store_write_receiver.take() {
            let writer = StoreWriter::new(
                self.store.clone(),
                self.settings_store.clone(),
                self.store_write_failures.clone(),
                cx.clock().clone(),
            );
            match std::thread::Builder::new()
                .name("tcode-store-writer".into())
                .spawn(move || writer.run(writes))
            {
                Ok(handle) => self.store_writer = Some(handle),
                Err(error) => {
                    log::error!("could not start the session store writer: {error}");
                    self.store_writes.close();
                }
            }
        }
        if let Some(failures) = self.store_write_failure_receiver.take() {
            let host_cx = cx.clone();
            HostCx::spawn_detached(cx, async move {
                while let Ok(failure) = failures.recv().await {
                    host_cx.enqueue(move |state, cx| match failure {
                        StoreWriteFailure::Error(error) => state.report_error(error, cx),
                        StoreWriteFailure::StoreFailed(reason) => state.store_failed(&reason, cx),
                    });
                }
            });
        }
    }

    fn enqueue_store_write(&mut self, write: StoreWrite, cx: &mut HostCx) {
        let activity_id = match &write {
            StoreWrite::UpsertMeta { meta, .. } if !self.thread_activity.contains_key(&meta.id) => {
                Some(meta.id.clone())
            }
            _ => None,
        };
        self.start_store_writer(cx);
        if let Err(rejected) = self.store_writes.try_send(write) {
            log::error!("session store writer stopped before accepting a write");
            if let Some(StoreWriteFailure::Error(error)) = rejected
                .into_inner()
                .reject("the session store writer has stopped")
            {
                self.report_error(error, cx);
            }
        }
        if let Some(id) = activity_id {
            self.queue_activity_load(&id, cx);
        }
    }

    fn store_failed(&mut self, reason: &str, cx: &mut HostCx) {
        if std::mem::replace(&mut self.store_failed, true) {
            return;
        }
        log::error!("session store failed ({reason}); stopping every thread");
        self.shutdown_all(cx);
    }

    pub(crate) fn close_store(&mut self) -> std::io::Result<()> {
        self.settlement_timer = None;
        self.store_writes.close();
        if let Some(writer) = self.store_writer.take()
            && writer.join().is_err()
        {
            log::error!("the session store writer panicked");
        }
        self.store.close()
    }

    fn enqueue_settings(&mut self, settings: &Settings, cx: &mut HostCx) {
        if let Some(unreadable) = &mut self.settings_unreadable {
            if let Some(error) = unreadable.first_refusal() {
                self.report_error(RuntimeError::SettingsUnreadable { error }, cx);
            }
            return;
        }
        let mut settings = settings.clone();
        settings.source_control.status.clear();
        match serde_json::to_vec_pretty(&settings) {
            Ok(bytes) => self.enqueue_store_write(StoreWrite::WriteSettings(bytes), cx),
            Err(err) => self.report_error(
                RuntimeError::PersistSettings {
                    error: err.to_string(),
                },
                cx,
            ),
        }
    }

    pub(super) fn settings_change_refused(&mut self, cx: &mut HostCx) -> bool {
        let Some(unreadable) = &mut self.settings_unreadable else {
            return false;
        };
        let error = unreadable.refusal();
        self.report_error(RuntimeError::SettingsUnreadable { error }, cx);
        true
    }

    fn persist_settings(&mut self, cx: &mut HostCx) {
        self.executions.settings_changed(&self.settings);
        self.resume_provider_queues(cx);
        let settings = self.settings.clone();
        self.enqueue_settings(&settings, cx);
    }

    fn emit_domain(&self, topic: Topic, event: ServerEvent, cx: &mut HostCx) {
        cx.emit_domain(topic, event);
    }
}

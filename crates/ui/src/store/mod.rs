use crate::motion::Instant;
use crate::session::{Emits, Subscription as Observation, Task};
use crate::ui_prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use tcode_client::{
    ConnectionState, HostLink,
    host::{ClientHost, LiveHost},
};
use tcode_core::{
    git::{GitFileEntry, MenuItem, QuickAction, menu_items, quick_action},
    project::{Project, ProjectGroup, SessionMeta, descendant_session_ids, group_sessions},
    provider_models::{ResolvedModel, picker_models, resolve_models},
    provider_status::ProviderSnapshot,
    session::{ReviewComment, StoredEvent, Timeline},
    settings::{
        BrowserSettings, ProfileSettingsPatch, ProjectSort, ProviderSettings, ResolvedProfile,
        Settings,
    },
    ui::{ConversationDestination, RightTab},
};
use tcode_protocol::{AcpMarketplaceItem, RuntimeNotification as RuntimeEvent};
use tcode_protocol::{
    ArchivedSessions, Command, CommandResponse, DiskUsageState, EventEnvelope,
    ExternalImportStatus, ExternalThread, GitDiffResult, GitDiffScope, GitStatusStatus,
    IndexSummary, ProtocolError, ProviderVersionStatus, ProvidersStatus, Query, QueryResponse,
    Scope, ScopedProviderChoice, ServerEvent, SessionContentHits, SessionPlan, SessionStatus,
    StorageMigration, Subscription, Topic,
};
pub(crate) mod terminal;
pub(crate) use terminal::ClientTerminal;
pub(crate) use terminal::TerminalWorkspace;

use crate::composer::Attached;
use crate::conversation_ui::{ConversationUiState, DiffFocus};

macro_rules! extract_query {
    (io: $self:expr, $query:expr, $pat:pat => $out:expr, $kind:literal, $cx:expr) => {{
        let host = $self.host.clone();
        let query = $query;
        $cx.spawn(async move |_| match host.query(query).await {
            Ok($pat) => Ok($out),
            Ok(_) => Err(protocol_io_error(format!("unexpected {} response", $kind))),
            Err(error) => Err(protocol_io_error(error.message)),
        })
    }};
    ($self:expr, $query:expr, $pat:pat => $out:expr, $kind:literal, $cx:expr) => {{
        let host = $self.host.clone();
        let query = $query;
        $cx.spawn(async move |_| match host.query(query).await {
            Ok($pat) => Ok($out),
            Ok(_) => Err(format!("unexpected {} response", $kind)),
            Err(error) => Err(error.message),
        })
    }};
}

macro_rules! query_intents {
    ($(
        $(#[guard($guard:path)])?
        $(@$mode:ident)?
        $vis:vis fn $name:ident ($($arg:ident : $ty:ty),* $(,)?) -> $ret:ty
            => $query:expr => $pat:pat => $out:expr, $kind:literal;
    )*) => {
        $(
            $vis fn $name(&self $(, $arg: $ty)*, cx: &mut ClientUi) -> $ret {
                $(if !$guard(self) { return self.unavailable(cx); })?
                extract_query!($($mode :)? self, $query, $pat => $out, $kind, cx)
            }
        )*
    };
}

macro_rules! activity_flags {
    ($( $vis:vis fn $name:ident => $field:ident ; )*) => {
        $(
            $vis fn $name(&self, session_id: &str) -> bool {
                self.activity(session_id).is_some_and(|a| a.$field)
            }
        )*
    };
}

#[derive(Default)]
pub(crate) struct TopicHold(usize);

impl TopicHold {
    pub(crate) fn active(&self) -> bool {
        self.0 > 0
    }

    fn hold(&mut self) -> bool {
        self.0 += 1;
        self.0 == 1
    }

    fn release(&mut self) -> bool {
        self.0 = self.0.saturating_sub(1);
        self.0 == 0
    }
}

mod apply;
mod chat_queries;
pub(crate) use chat_queries::Arrival;
pub(crate) use chat_queries::{Attention, MessageSource, SubThreadState};
mod command_output;
mod deletion;
mod drafts;
pub(crate) use drafts::{DraftTarget, draft_choices};
mod history;
pub(crate) use history::Receipt;
mod providers;
pub(crate) use providers::AgentChoice;
pub(crate) mod images;
mod intents;
mod preview;
mod right_panel;
mod settled;
mod side_questions;
pub(crate) use preview::{PreviewPlace, PreviewReleased};
pub(crate) use settled::FOUND_SETTLED;
pub use settled::SettledHeld;
pub(crate) use side_questions::{SideQuestion, SideQuestionState};
mod thread;
pub(crate) use images::{
    ImageHost, MAX_PREVIEW_PIXELS, MediaState, image_preview, item_image_preview,
    pull_request_media, pull_request_media_state, remote_image, retry_failed_pull_request_media,
};
use thread::{Part, ThreadReplica};
mod moves;
mod snapshots;

pub(crate) use snapshots::PanelState;
pub use snapshots::{ComposerCheckoutState, ComposerQueue, ComposerState};
pub use tcode_protocol::ForkAvailability;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopicKind {
    SessionEvents,
    SessionStatus,
    SessionPlan,
    Index,
    SpaceIndex,
    Scope,
    Settings,
    Providers,
    GitStatus,
    RuntimeEvents,
    Terminal,
    CommandOutput,
    Preview,
    ExternalImport,
    Hosting,
    StorageMigration,
    DiskUsage,
    ProjectMoves,
    ProjectClones,
    Speech,
}

impl From<&Topic> for TopicKind {
    fn from(topic: &Topic) -> Self {
        match topic {
            Topic::SessionEvents { .. } => Self::SessionEvents,
            Topic::SessionStatus { .. } => Self::SessionStatus,
            Topic::SessionPlan { .. } => Self::SessionPlan,
            Topic::SpaceIndex { .. } => Self::Index,
            Topic::Scope => Self::Index,
            Topic::Index => Self::Index,
            Topic::Settings => Self::Settings,
            Topic::Providers => Self::Providers,
            Topic::GitStatus { .. } => Self::GitStatus,
            Topic::RuntimeEvents => Self::RuntimeEvents,
            Topic::Terminal { .. } => Self::Terminal,
            Topic::CommandOutput { .. } => Self::CommandOutput,
            Topic::Preview { .. } | Topic::PreviewSession { .. } | Topic::DevServers { .. } => {
                Self::Preview
            }
            Topic::ExternalImport { .. } => Self::ExternalImport,
            Topic::Hosting => Self::Hosting,
            Topic::StorageMigration => Self::StorageMigration,
            Topic::DiskUsage => Self::DiskUsage,
            Topic::ProjectMoves => Self::ProjectMoves,
            Topic::ProjectClones => Self::ProjectClones,
            Topic::SpeechModel | Topic::Dictation { .. } => Self::Speech,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreChange {
    pub topic: TopicKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TerminalChange {
    pub terminal_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowThread {
    pub session_id: String,
    pub replacing: Option<String>,
    pub asked: bool,
    pub beside: Option<String>,
}

pub(crate) fn observe_store_topics<V: 'static>(
    store: &Model<WorkspaceStore>,
    topics: &'static [TopicKind],
    cx: &mut ModelCx<V>,
) -> Observation {
    cx.subscribe(store, move |_, _, change: &StoreChange, cx| {
        if topics.contains(&change.topic) {
            cx.changed();
        }
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkspaceAttachment {
    Local,
    Remote { host_id: String, host_name: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(from = "String", into = "String")]
pub enum HostKey {
    Local,
    Remote(String),
}

impl From<String> for HostKey {
    fn from(name: String) -> Self {
        if name == "local" {
            Self::Local
        } else {
            Self::Remote(name)
        }
    }
}

impl HostKey {
    pub fn name(&self) -> &str {
        match self {
            Self::Local => "local",
            Self::Remote(host_id) => host_id,
        }
    }
}

impl From<HostKey> for String {
    fn from(host: HostKey) -> Self {
        match host {
            HostKey::Local => "local".into(),
            HostKey::Remote(host_id) => host_id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ThreadKey {
    pub host: HostKey,
    pub session_id: String,
}

#[cfg(preview_backend)]
pub(crate) type PreviewTarget = (
    tcode_client::pairing::PairedHost,
    std::sync::Arc<dyn tcode_client::host::TunnelOpener>,
);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum WorkspaceScope {
    #[default]
    Full,
    Space {
        space_id: String,
        space_name: String,
    },
}

impl WorkspaceScope {
    pub fn is_full(&self) -> bool {
        matches!(self, Self::Full)
    }
}

pub struct WorkspaceStore {
    host: HostLink,
    scope: WorkspaceScope,
    space_policy: Option<tcode_protocol::SpacePolicy>,
    view_only: bool,
    scoped_providers: Vec<ScopedProviderChoice>,
    attachment: WorkspaceAttachment,
    client_host: Option<Rc<dyn ClientHost>>,
    #[cfg_attr(not(preview_backend), allow(dead_code))]
    current_host: Option<LiveHost>,
    image_host: images::ImageHost,
    attachment_tasks: Vec<Task<()>>,
    _device_name: Observation,
    terminals: HashMap<u64, std::rc::Rc<ClientTerminal>>,
    remote_preview: (
        async_channel::Sender<EventEnvelope>,
        async_channel::Receiver<EventEnvelope>,
    ),
    preview: preview::PreviewReplica,
    import_statuses: HashMap<String, Option<ExternalImportStatus>>,
    storage_migration: Option<StorageMigration>,
    storage_migration_holds: TopicHold,
    disk_usage: DiskUsageState,
    disk_usage_holds: TopicHold,
    project_moves: moves::ProjectMoves,
    project_clones: Vec<tcode_protocol::ProjectClone>,
    group_label: Option<String>,
    connection_state: ConnectionState,
    closed_to_devices: bool,
    host_clock_offset_ms: i64,
    host_home: Option<PathBuf>,
    index_replica: (Vec<SessionMeta>, Vec<Project>),
    index_positions: HashMap<String, usize>,
    index_summary: IndexSummary,
    thread_list_revision: u64,
    archived_replica: Option<ArchivedSessions>,
    archived_failure: Option<(u64, String)>,
    archived_holds: TopicHold,
    archived_task: Option<Task<()>>,
    settled_shelves: HashMap<tcode_protocol::SettledScope, settled::SettledShelf>,
    family_tasks: HashMap<String, Task<()>>,
    family_unread: HashSet<String>,
    this: crate::session::WeakModel<Self>,
    removed_session: Option<SessionMeta>,
    settings_replica: Settings,
    member_settings_unreadable: bool,
    settings_hydrated: bool,
    baseline_topics: HashSet<Topic>,
    told_unreadable: bool,
    applied_scope_request: Option<u64>,
    index_hydrated: bool,
    conversation_on_screen: bool,
    threads: HashMap<String, ThreadReplica>,
    timeline_leases: HashMap<String, usize>,
    status_leases: HashMap<String, usize>,
    selection_generation: u64,
    providers_replica: ProvidersStatus,
    pending_chat_turn: Option<(String, usize)>,
    anchor_turn_task: Option<Task<()>>,
    native_rewind_prefills: HashMap<String, RewindPrefill>,
    left_parents: HashMap<String, String>,
    composer_appends: HashMap<String, String>,
    attached: HashMap<String, Model<Attached>>,
    side_questions: HashMap<String, Vec<SideQuestion>>,
    next_side_question: u64,
    conversation_ui: HashMap<ConversationDestination, ConversationUiState>,
    open_pull_requests: HashMap<String, tcode_core::pull_request::PullRequestKey>,
    draft_fallback_pending: bool,
    creation_request_generation: u64,
    refused: async_channel::Sender<ProtocolError>,
    member_settings: async_channel::Sender<(String, serde_json::Value)>,
}

enum Reach {
    Store,
    Thread(String, &'static [Part]),
    Terminal(u64),
    Preview(Vec<String>),
}

struct SnapshotWindow {
    from: u64,
    end: u64,
    total: u64,
    total_turns: usize,
}

const KEPT_THREADS: usize = 4;

pub(crate) fn dual_seat(
    dual: &tcode_protocol::DualStatus,
    role: agent::DualRole,
) -> &tcode_protocol::DualSeat {
    match role {
        agent::DualRole::Lead => &dual.lead,
        agent::DualRole::Executor => &dual.executor,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RewindTarget {
    pub undoes_hand_over: bool,
    pub checkpoint_id: String,
    pub modes: Vec<agent::RewindMode>,
    pub rewind: tcode_protocol::RewindStatus,
    pub returns: bool,
    pub in_progress: bool,
    pub later_turns: usize,
    pub undo_open: bool,
    pub delegated_after: usize,
    pub queued: usize,
    pub turn_running: bool,
    pub worktree: bool,
    pub harness: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkTarget {
    pub turn: usize,
    pub checkpoint_id: Option<String>,
    pub blocked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewindPrefill {
    pub text: String,
    pub attachments: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub bytes: Vec<u8>,
    pub suggested_name: String,
    pub mime: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedDeletion {
    pub archived: usize,
    pub unarchived: usize,
    roots: Vec<String>,
}

pub(crate) struct DiffActiveState {
    pub session: String,
    pub cwd: PathBuf,
    pub branches: Vec<String>,
}

pub(crate) struct CommitDialogState {
    pub files: Vec<GitFileEntry>,
    pub branch: Option<String>,
    pub on_default_branch: bool,
    pub error: Option<String>,
}

fn protocol_io_error(message: impl Into<String>) -> std::io::Error {
    std::io::Error::other(message.into())
}

impl WorkspaceStore {
    fn destination(status: &SessionStatus) -> ConversationDestination {
        if status.draft
            && let Some(project_id) = status.project_id.clone()
        {
            ConversationDestination::ProjectDraft(project_id)
        } else {
            ConversationDestination::Thread(status.session_id.clone())
        }
    }

    pub fn new_attached(
        host: HostLink,
        attachment: WorkspaceAttachment,
        client_host: Option<Rc<dyn ClientHost>>,
        current_host: Option<LiveHost>,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let image_host = images::HostImages::open(host.clone(), cx);
        let device = crate::device::DevicePreferences::entity(cx);
        let device_name = cx.observe(&device, |store, _, cx| {
            store.rename_preview_client(crate::device::DevicePreferences::device_name(cx))
        });
        let remote = host.is_remote();
        let (refused, refusals) = async_channel::unbounded();
        let (member_settings, member_settings_changes) = async_channel::unbounded();
        let mut store = Self {
            host: host.clone(),
            scope: WorkspaceScope::Full,
            space_policy: None,
            view_only: false,
            scoped_providers: Vec::new(),
            attachment,
            client_host,
            current_host,
            image_host,
            attachment_tasks: Vec::new(),
            _device_name: device_name,
            terminals: HashMap::new(),
            remote_preview: async_channel::unbounded(),
            preview: preview::PreviewReplica::new(
                crate::device::DevicePreferences::device_name(cx),
                !remote,
            ),
            import_statuses: HashMap::new(),
            connection_state: if remote {
                host.connection_state()
            } else {
                ConnectionState::Connected { path: None }
            },
            closed_to_devices: false,
            host_clock_offset_ms: 0,
            host_home: None,
            index_replica: (Vec::new(), Vec::new()),
            index_positions: HashMap::new(),
            index_summary: IndexSummary::default(),
            thread_list_revision: 0,
            archived_replica: None,
            archived_failure: None,
            archived_holds: TopicHold::default(),
            archived_task: None,
            settled_shelves: HashMap::new(),
            family_tasks: HashMap::new(),
            family_unread: HashSet::new(),
            this: cx.weak(),
            storage_migration: None,
            storage_migration_holds: TopicHold::default(),
            disk_usage: DiskUsageState::default(),
            disk_usage_holds: TopicHold::default(),
            project_moves: Default::default(),
            project_clones: Vec::new(),
            group_label: None,
            removed_session: None,
            settings_replica: Settings::default(),
            member_settings_unreadable: false,
            settings_hydrated: false,
            baseline_topics: HashSet::new(),
            told_unreadable: false,
            applied_scope_request: None,
            index_hydrated: false,
            conversation_on_screen: false,
            threads: HashMap::new(),
            timeline_leases: HashMap::new(),
            status_leases: HashMap::new(),
            selection_generation: 0,
            providers_replica: ProvidersStatus::default(),
            pending_chat_turn: None,
            left_parents: HashMap::new(),
            anchor_turn_task: None,
            native_rewind_prefills: HashMap::new(),
            composer_appends: HashMap::new(),
            attached: HashMap::new(),
            side_questions: HashMap::new(),
            next_side_question: 0,
            conversation_ui: HashMap::new(),
            open_pull_requests: HashMap::new(),
            draft_fallback_pending: false,
            creation_request_generation: 0,
            refused,
            member_settings,
        };
        use crate::ContextSpawnExt as _;
        store.attachment_tasks.push(cx.spawn_recv(
            member_settings_changes,
            |_, (key, settings), cx| {
                crate::device::DevicePreferences::set_member_settings(&key, settings, cx);
            },
        ));
        store
            .attachment_tasks
            .push(cx.spawn_recv(refusals, |_, error, cx| {
                cx.emit(RuntimeEvent::Error(tcode_protocol::RuntimeError::External(
                    error.message,
                )));
            }));
        let _ = host.subscribe(Subscription::new(Topic::Scope));
        store
            .attachment_tasks
            .push(cx.spawn_recv(host.events(), |store, envelope, cx| {
                store.receive(envelope, cx);
            }));
        store
            .attachment_tasks
            .push(cx.spawn_recv(host.delivery_changes(), |_, (), cx| {
                cx.emit(StoreChange {
                    topic: TopicKind::SessionEvents,
                });
                cx.changed();
            }));
        if remote {
            store.attachment_tasks.push(cx.spawn_recv(
                host.connection_state_changes(),
                |store, state, cx| {
                    cx.emit(state.clone());
                    store.apply_connection_state(state);
                    cx.emit(StoreChange {
                        topic: TopicKind::Index,
                    });
                    cx.emit(StoreChange {
                        topic: TopicKind::SessionStatus,
                    });
                    cx.changed();
                },
            ));
            store.attachment_tasks.push(cx.spawn_recv(
                host.transfer_questions(),
                |store, question, cx| {
                    crate::attachments::answer_download(store.attachment_link(), question, cx);
                },
            ));
        }

        store
    }

    #[cfg(preview_backend)]
    pub(crate) fn preview_reply(
        &mut self,
        request_id: u64,
        response: Result<tcode_protocol::PreviewResponse, String>,
    ) {
        self.dispatch(tcode_protocol::Command::PreviewReply {
            request_id,
            response,
        });
    }

    #[cfg(preview_backend)]
    pub(crate) fn remote_preview_requests(&self) -> async_channel::Receiver<EventEnvelope> {
        self.remote_preview.1.clone()
    }

    #[cfg(preview_backend)]
    pub(crate) fn preview_proxy(&self) -> Result<Option<PreviewTarget>, String> {
        if !self.is_remote() {
            return Ok(None);
        }
        self.machine_tunnels()
            .map(Some)
            .ok_or_else(|| "remote preview requires a paired machine connection".into())
    }

    pub(crate) fn machine_tunnels(
        &self,
    ) -> Option<(
        tcode_client::pairing::PairedHost,
        std::sync::Arc<dyn tcode_client::host::TunnelOpener>,
    )> {
        self.current_host
            .as_ref()
            .filter(|live| Some(live.snapshot().host_id.as_str()) == self.remote_host_id())
            .and_then(|live| Some((live.snapshot(), live.tunnels()?)))
    }

    pub(crate) fn host_home(&self) -> Option<&Path> {
        self.host_home.as_deref()
    }

    pub(crate) fn host_now_millis(&self, cx: &ClientUi) -> u64 {
        crate::time::now_millis(cx).saturating_add_signed(self.host_clock_offset_ms)
    }

    pub(crate) fn host_now_secs(&self, cx: &ClientUi) -> u64 {
        self.host_now_millis(cx) / 1000
    }

    pub(crate) fn host_moment_here(&self, host_ms: u64) -> u64 {
        host_ms.saturating_add_signed(-self.host_clock_offset_ms)
    }

    pub(crate) fn host_moment_here_secs(&self, host_secs: u64) -> u64 {
        self.host_moment_here(host_secs.saturating_mul(1000)) / 1000
    }

    pub(crate) fn can_manage_host(&self) -> bool {
        self.may_operate() && self.baseline_topics.contains(&Topic::Scope)
    }

    pub(crate) fn host_link(&self) -> HostLink {
        self.host.clone()
    }

    pub fn may_operate(&self) -> bool {
        self.scope.is_full() && !self.view_only
    }

    pub fn view_only(&self) -> bool {
        self.view_only
    }

    pub fn space_allows(&self, allowed: impl FnOnce(&tcode_protocol::SpacePolicy) -> bool) -> bool {
        !self.view_only && self.space_reaches(allowed)
    }

    fn space_reaches(&self, allowed: impl FnOnce(&tcode_protocol::SpacePolicy) -> bool) -> bool {
        self.space_policy.as_ref().is_none_or(allowed)
    }

    pub fn space_policy(&self) -> Option<&tcode_protocol::SpacePolicy> {
        self.space_policy.as_ref()
    }

    pub fn scope(&self) -> &WorkspaceScope {
        &self.scope
    }

    pub(crate) fn offers_preview(&self) -> bool {
        self.may_operate() && crate::preview_backend()
    }

    fn index_topic(&self) -> Topic {
        match &self.scope {
            WorkspaceScope::Full => Topic::Index,
            WorkspaceScope::Space { space_id, .. } => Topic::SpaceIndex {
                space_id: space_id.clone(),
            },
        }
    }

    pub(crate) fn host_title(&self) -> smol_str::SmolStr {
        match self.host_key() {
            HostKey::Local => tr!("hosts.this_computer").into(),
            HostKey::Remote(_) => self.machine_label().into(),
        }
    }

    pub fn machine_label(&self) -> String {
        let machine = self.remote_host_name().unwrap_or_default();
        match &self.scope {
            WorkspaceScope::Full => self.group_label.as_deref().unwrap_or(machine).to_owned(),
            WorkspaceScope::Space { space_name, .. } => {
                tr_s!("member.connection", space = space_name, machine = machine)
            }
        }
    }

    pub fn space_label(&self) -> Option<String> {
        match &self.scope {
            WorkspaceScope::Full => None,
            WorkspaceScope::Space { space_name, .. } => {
                Some(tr_s!("member.space", space = space_name))
            }
        }
    }

    fn member_settings_key(&self) -> String {
        match &self.scope {
            WorkspaceScope::Space { space_id, .. } => {
                format!("{}:{space_id}", self.remote_host_id().unwrap_or_default())
            }
            WorkspaceScope::Full => String::new(),
        }
    }

    fn save_member_settings(&self) {
        if self.member_settings_unreadable {
            return;
        }
        let _ = self.member_settings.try_send((
            self.member_settings_key(),
            serde_json::to_value(&self.settings_replica).unwrap(),
        ));
    }

    fn apply_scope(&mut self, scope: &Scope, view_only: bool, cx: &mut ModelCx<Self>) {
        let access_changed = self.view_only != view_only;
        self.view_only = view_only;
        if view_only && access_changed {
            for subscription in self.host.subscriptions() {
                if matches!(
                    subscription.topic,
                    Topic::Preview { .. }
                        | Topic::PreviewSession { .. }
                        | Topic::Hosting
                        | Topic::Terminal { .. }
                        | Topic::DiskUsage
                        | Topic::ExternalImport { .. }
                        | Topic::ProjectClones
                ) {
                    let _ = self.host.unsubscribe(subscription);
                }
            }
        }
        let next = match scope {
            Scope::Full => WorkspaceScope::Full,
            Scope::Space {
                space_id,
                space_name,
                ..
            } => WorkspaceScope::Space {
                space_id: space_id.clone(),
                space_name: space_name.clone(),
            },
        };
        let changed = self.scope != next;
        if changed || (view_only && access_changed) {
            self.preview.withdraw(cx);
        }
        let needs_baseline = changed || access_changed || self.applied_scope_request.is_none();
        if changed {
            for subscription in self.host.subscriptions() {
                if subscription.topic != Topic::Scope {
                    let _ = self.host.unsubscribe(subscription);
                }
            }
            self.selection_moved_on();
            for session_id in self.open_threads() {
                self.close_thread(&session_id, cx);
            }
            self.threads.clear();
            self.conversation_ui.clear();
            self.index_replica = Default::default();
            self.reindex_sessions();
            self.index_summary = Default::default();
            self.settled_shelves.clear();
            self.family_tasks.clear();
            self.family_unread.clear();
            self.draft_fallback_pending = false;
        }
        if needs_baseline {
            self.archived_replica = None;
            self.archived_failure = None;
            self.archived_task = None;
            self.baseline_topics.clear();
            self.index_hydrated = false;
            self.settings_hydrated = false;
            self.providers_replica = Default::default();
            self.scoped_providers.clear();
            self.forget_project_moves();
            self.project_clones.clear();
        }
        self.baseline_topics.insert(Topic::Scope);
        self.scope = next;
        self.space_policy = match scope {
            Scope::Full => None,
            Scope::Space { policy, .. } => Some(policy.clone()),
        };
        match scope {
            Scope::Full if needs_baseline => {
                for topic in [
                    Topic::Settings,
                    Topic::Index,
                    Topic::Providers,
                    Topic::RuntimeEvents,
                ] {
                    let _ = self.host.subscribe(Subscription {
                        known_index: (topic == Topic::Index)
                            .then(|| self.cached_index_fingerprint())
                            .flatten(),
                        topic,
                        after: None,
                    });
                }
                self.follow_project_moves();
                if !view_only && self.host_takes(tcode_protocol::BuildVersion::clones_projects) {
                    let _ = self.host.subscribe(Subscription::new(Topic::ProjectClones));
                }
                if crate::preview_backend() && !view_only {
                    self.offer_preview();
                }
                for session_id in self.open_threads() {
                    self.reopen_thread(&session_id, cx);
                }
            }
            Scope::Full => {}
            Scope::Space {
                space_name,
                projects,
                providers,
                ..
            } => {
                if changed {
                    let saved = crate::device::DevicePreferences::member_settings(
                        &self.member_settings_key(),
                        cx,
                    );
                    self.member_settings_unreadable = false;
                    self.settings_replica = match saved.map(serde_json::from_value) {
                        None => Settings::default(),
                        Some(Ok(settings)) => settings,
                        Some(Err(error)) => {
                            self.member_settings_unreadable = true;
                            cx.emit(RuntimeEvent::Error(
                                tcode_protocol::RuntimeError::FileUnreadable {
                                    error: format!(
                                        "this device's settings for {space_name}: {error}"
                                    ),
                                },
                            ));
                            Settings::default()
                        }
                    };
                }
                self.settings_hydrated = true;
                self.index_replica.1 = projects.clone();
                self.scoped_providers = providers.clone();
                self.providers_replica = Default::default();
                for choice in providers {
                    self.providers_replica
                        .model_catalogs
                        .entry(choice.provider)
                        .or_default()
                        .extend(choice.models.clone());
                }
                if needs_baseline {
                    let _ = self.host.subscribe(Subscription {
                        known_index: self.cached_index_fingerprint(),
                        topic: self.index_topic(),
                        after: None,
                    });
                }
            }
        }
        for topic in [TopicKind::Settings, TopicKind::Providers, TopicKind::Index] {
            cx.emit(StoreChange { topic });
        }
    }

    pub fn is_own(&self) -> bool {
        matches!(self.attachment, WorkspaceAttachment::Local)
    }

    pub fn is_remote(&self) -> bool {
        self.host.is_remote()
    }

    pub(crate) fn host_takes(&self, takes: fn(&tcode_protocol::BuildVersion) -> bool) -> bool {
        !self.is_remote()
            || self
                .current_host
                .as_ref()
                .and_then(|live| live.snapshot().version)
                .is_some_and(|version| takes(&version))
    }

    pub fn host_key(&self) -> HostKey {
        match &self.attachment {
            WorkspaceAttachment::Local => HostKey::Local,
            WorkspaceAttachment::Remote { host_id, .. } => HostKey::Remote(host_id.clone()),
        }
    }

    pub(crate) fn thread_key(&self, session_id: &str) -> ThreadKey {
        ThreadKey {
            host: self.host_key(),
            session_id: session_id.to_owned(),
        }
    }

    pub(crate) fn session_of(&self, thread: ThreadKey) -> Option<String> {
        (thread.host == self.host_key()).then_some(thread.session_id)
    }

    pub(crate) fn retitle_host(&mut self, title: &str, cx: &mut ModelCx<Self>) {
        if let WorkspaceAttachment::Remote { host_name, .. } = &mut self.attachment
            && host_name != title
        {
            *host_name = title.to_owned();
            self.thread_list_revision += 1;
            cx.emit(StoreChange {
                topic: TopicKind::Index,
            });
            cx.changed();
        }
    }

    pub fn remote_host_name(&self) -> Option<&str> {
        match &self.attachment {
            WorkspaceAttachment::Local => None,
            WorkspaceAttachment::Remote { host_name, .. } => Some(host_name),
        }
    }

    pub(crate) fn image_host(&self) -> images::ImageHost {
        self.image_host
    }

    pub fn remote_host_id(&self) -> Option<&str> {
        match &self.attachment {
            WorkspaceAttachment::Local => None,
            WorkspaceAttachment::Remote { host_id, .. } => Some(host_id),
        }
    }

    pub fn connection_state(&self) -> ConnectionState {
        match &self.connection_state {
            ConnectionState::Connected { path } if !self.baseline_ready() => {
                ConnectionState::Syncing { path: path.clone() }
            }
            ConnectionState::Syncing { path } if self.baseline_ready() => {
                ConnectionState::Connected { path: path.clone() }
            }
            state => state.clone(),
        }
    }

    pub(crate) fn closed_to_devices(&self) -> bool {
        self.closed_to_devices
    }

    fn apply_connection_state(&mut self, state: ConnectionState) {
        let restarts = match &state {
            ConnectionState::Syncing { .. } => {
                !matches!(self.connection_state, ConnectionState::Syncing { .. })
            }
            ConnectionState::Reconnecting { .. } | ConnectionState::Offline { .. } => true,
            ConnectionState::Connected { .. } => matches!(
                self.connection_state,
                ConnectionState::Reconnecting { .. } | ConnectionState::Offline { .. }
            ),
        };
        let scope_is_current = self.applied_scope_request.is_some()
            && self.applied_scope_request == self.host.subscription_request_id(&Topic::Scope);
        let disconnected = matches!(
            self.host.connection_state(),
            ConnectionState::Reconnecting { .. } | ConnectionState::Offline { .. }
        );
        if restarts && (!scope_is_current || disconnected) {
            self.baseline_topics.clear();
            self.archived_task = None;
        }
        self.closed_to_devices = match &state {
            ConnectionState::Connected { .. } | ConnectionState::Syncing { .. } => false,
            ConnectionState::Reconnecting {
                reason: Some(tcode_client::ConnectionFailure::AccessClosed),
                ..
            }
            | ConnectionState::Offline {
                reason: tcode_client::ConnectionFailure::AccessClosed,
            } => true,
            ConnectionState::Reconnecting { .. } | ConnectionState::Offline { .. } => {
                self.closed_to_devices
            }
        };
        self.connection_state = state;
    }

    pub(crate) fn pending_sessions(&self) -> Vec<(String, String)> {
        let mut sessions = Vec::new();
        for (_, command) in self.host.pending_commands() {
            let (id, preview) = match command {
                Command::SendTurn {
                    session_id, text, ..
                }
                | Command::ScheduleTurn {
                    session_id, text, ..
                }
                | Command::Steer {
                    session_id, text, ..
                }
                | Command::ConfirmRelayAndSend {
                    session_id, text, ..
                } => (session_id, text),
                _ => continue,
            };
            if !sessions.iter().any(|(existing, _)| *existing == id) {
                sessions.push((id, preview));
            }
        }
        sessions
    }

    pub(crate) fn delivery_messages_for(
        &self,
        session_id: Option<&str>,
        cx: &ClientUi,
    ) -> Vec<(String, String, Option<String>, bool)> {
        let active = session_id.unwrap_or_default();
        let message = |command: &Command| match command {
            Command::SendTurn {
                session_id, text, ..
            }
            | Command::ScheduleTurn {
                session_id, text, ..
            }
            | Command::Steer {
                session_id, text, ..
            }
            | Command::ConfirmRelayAndSend {
                session_id, text, ..
            } if session_id == active => Some(text.clone()),
            _ => None,
        };
        self.host
            .pending_commands()
            .into_iter()
            .filter_map(|(key, command)| message(&command).map(|text| (key, text, None, false)))
            .chain(
                self.host
                    .failed_commands()
                    .into_iter()
                    .filter_map(|(entry, error)| {
                        message(&entry.command)
                            .map(|text| (entry.key, text, Some(error.message), false))
                    }),
            )
            .chain(
                self.host
                    .acknowledged_commands()
                    .into_iter()
                    .filter_map(|entry| {
                        let text = message(&entry.command)?;
                        let thread = self.watched(Some(active), Part::Timeline, cx);
                        if let Some(thread) = thread {
                            thread.watch(Part::Status, cx);
                        }
                        let queued = thread
                            .and_then(|thread| thread.status.as_ref())
                            .is_some_and(|status| {
                                status.queued_messages.iter().any(|message| {
                                    message.delivery_key.as_deref() == Some(entry.key.as_str())
                                })
                            });
                        let recorded = thread
                            .and_then(|thread| thread.history.as_ref())
                            .is_some_and(|held| {
                                held.records.iter().any(|record| {
                                    Self::record_delivery_key(record) == Some(entry.key.as_str())
                                })
                            });
                        if queued || recorded {
                            self.host.retire_acknowledged_message(&entry.key);
                            None
                        } else {
                            Some((entry.key, text, None, true))
                        }
                    }),
            )
            .collect()
    }

    fn record_delivery_key(record: &StoredEvent) -> Option<&str> {
        let id = match &record.event {
            agent::AgentEvent::SteerRequested { request_id, .. } => request_id.as_str(),
            agent::AgentEvent::ItemCompleted(item) | agent::AgentEvent::ItemStarted(item) => {
                item.id.as_str()
            }
            _ => return None,
        };
        id.strip_prefix("local-user-")
            .or_else(|| id.strip_prefix("local-steer-"))
    }

    fn retire_record_delivery(&self, session_id: &str, record: &StoredEvent) {
        if let Some(key) = Self::record_delivery_key(record) {
            self.retire_delivery_for(session_id, key);
        }
    }

    fn retire_delivery_for(&self, session_id: &str, key: &str) {
        let matches_session = self
            .host
            .acknowledged_commands()
            .iter()
            .any(|entry| entry.key == key && entry.command.session_id() == Some(session_id))
            || self
                .host
                .pending_commands()
                .iter()
                .any(|(pending_key, command)| {
                    pending_key == key && command.session_id() == Some(session_id)
                });
        if matches_session {
            self.host.retire_acknowledged_message(key);
        }
    }

    pub(crate) fn approval_delivery_pending_for(
        &self,
        session: Option<&str>,
        request: &str,
    ) -> bool {
        self.host.pending_commands().iter().any(|(_, command)| {
            matches!(command,
            Command::RespondApproval { request_id, session_id, .. }
            if request_id == request && Some(session_id.as_str()) == session)
        })
    }

    pub(crate) fn user_input_delivery_pending_for(&self, session: &str, request: &str) -> bool {
        self.host.pending_commands().iter().any(|(_, command)| {
            matches!(command,
            Command::RespondUserInput { request_id, session_id, .. }
            if request_id == request && session_id == session)
        })
    }

    pub(crate) fn retry_delivery(&self, key: &str, cx: &mut ModelCx<Self>) {
        if let Err(error) = self.host.retry_failed(key) {
            cx.emit(RuntimeEvent::Error(tcode_protocol::RuntimeError::External(
                error.message,
            )));
        }
    }

    pub(crate) fn discard_delivery(&self, key: &str) {
        self.host.discard_failed(key);
    }

    pub fn baseline_ready(&self) -> bool {
        self.baseline_ready_for(None)
            && self
                .open_threads()
                .iter()
                .all(|id| self.baseline_ready_for(Some(id)))
    }

    pub fn baseline_ready_for(&self, session_id: Option<&str>) -> bool {
        self.baseline_topics.contains(&Topic::Scope)
            && self.baseline_topics.contains(&self.index_topic())
            && (!self.scope.is_full() || self.baseline_topics.contains(&Topic::Settings))
            && session_id.is_none_or(|id| {
                self.baseline_topics.contains(&Topic::SessionStatus {
                    session_id: id.to_owned(),
                }) && self.baseline_topics.contains(&Topic::SessionPlan {
                    session_id: id.to_owned(),
                }) && self.baseline_topics.contains(&Topic::SessionEvents {
                    session_id: id.to_owned(),
                })
            })
    }

    pub fn threads_loading(&self) -> bool {
        !self.index_hydrated
            || !self.settings_hydrated
            || (!self.connection_state().is_connected()
                && self.index_replica.0.is_empty()
                && self.index_replica.1.is_empty())
    }

    pub fn chat_loading_for(&self, session_id: Option<&str>, cx: &ClientUi) -> bool {
        if !self.delivery_messages_for(session_id, cx).is_empty() {
            return false;
        }
        if !self.index_hydrated || !self.settings_hydrated {
            return true;
        }
        match session_id {
            Some(id) => self.session_loading_for(id),
            None => self.threads_loading(),
        }
    }

    pub fn detach(&mut self, cx: &mut ClientUi) {
        for thread in self.threads.values_mut() {
            thread.history_task = None;
            thread.history_trim = None;
        }
        self.attachment_tasks.clear();
        for subscription in self.host.subscriptions() {
            let _ = self.host.unsubscribe(subscription);
        }
        self.host.close();
        self.remote_preview.0.close();
        self.remote_preview.1.close();
        images::HostImages::close(self.image_host, cx);
    }

    pub(crate) fn attached_for(
        &mut self,
        session_id: Option<&str>,
        cx: &mut ModelCx<Self>,
    ) -> Model<Attached> {
        let store = self.this.clone();
        let Some(session_id) = session_id else {
            return cx.model(|_| Attached::new(store, None));
        };
        self.attached
            .entry(session_id.to_owned())
            .or_insert_with(|| cx.model(|_| Attached::new(store, Some(session_id.to_owned()))))
            .clone()
    }

    fn sync_conversation_ui(&mut self, session_id: &str) {
        let Some(thread) = self.threads.get(session_id) else {
            return;
        };
        let destination = thread.status.as_ref().map(Self::destination);
        if let (
            Some(tcode_core::ui::ConversationDestination::ProjectDraft(draft)),
            Some(tcode_core::ui::ConversationDestination::Thread(_)),
        ) = (&thread.destination, &destination)
            && thread
                .status
                .as_ref()
                .is_some_and(|status| status.project_id.as_deref() == Some(draft.as_str()))
            && let Some(ui) = self
                .conversation_ui
                .remove(thread.destination.as_ref().unwrap())
        {
            self.conversation_ui
                .insert(destination.clone().unwrap(), ui);
        }
        if let Some((destination, status)) = destination.clone().zip(thread.status.as_ref()) {
            self.conversation_ui.entry(destination).or_insert_with(|| {
                ConversationUiState::new(
                    self.settings_replica.word_wrap_diffs,
                    status.terminal_open,
                    status.terminal_height,
                )
            });
        }
        if let Some(thread) = self.threads.get_mut(session_id) {
            thread.destination = destination;
        }
    }

    fn thread(&self, session_id: Option<&str>) -> Option<&ThreadReplica> {
        self.threads.get(session_id?)
    }

    fn watched(
        &self,
        session_id: Option<&str>,
        part: Part,
        cx: &ClientUi,
    ) -> Option<&ThreadReplica> {
        let thread = self.thread(session_id)?;
        thread.watch(part, cx);
        Some(thread)
    }

    fn thread_status(&self, session_id: Option<&str>, cx: &ClientUi) -> Option<&SessionStatus> {
        self.watched(session_id, Part::Status, cx)?.status.as_ref()
    }

    fn thread_timeline(&self, session_id: Option<&str>, cx: &ClientUi) -> Option<&Timeline> {
        self.watched(session_id, Part::Timeline, cx)?
            .timeline
            .as_ref()
    }

    fn thread_git(&self, session_id: Option<&str>, cx: &ClientUi) -> Option<&GitStatusStatus> {
        self.watched(session_id, Part::Status, cx)?.git.as_ref()
    }

    fn thread_conversation_ui(&self, session_id: Option<&str>) -> Option<&ConversationUiState> {
        self.conversation_ui
            .get(self.thread(session_id)?.destination.as_ref()?)
    }

    fn thread_conversation_ui_mut(
        &mut self,
        session_id: Option<&str>,
    ) -> Option<&mut ConversationUiState> {
        let destination = self.thread(session_id)?.destination.clone()?;
        self.conversation_ui.get_mut(&destination)
    }

    fn open_thread_mut(&mut self, session_id: &str) -> Option<&mut ThreadReplica> {
        self.threads
            .get_mut(session_id)
            .filter(|thread| thread.open)
    }

    pub(crate) fn set_conversation_on_screen(&mut self, on_screen: bool, cx: &mut ModelCx<Self>) {
        if !self.scope.is_full() && on_screen && !self.conversation_on_screen {
            for thread in self.threads.values_mut() {
                thread.read_acknowledged = None;
            }
        }
        self.conversation_on_screen = on_screen;
        self.acknowledge_read(cx);
    }

    fn acknowledge_read(&mut self, cx: &mut ModelCx<Self>) {
        if !self.conversation_on_screen {
            return;
        }
        let mut acknowledgements = Vec::new();
        for (session_id, thread) in &mut self.threads {
            if !thread.open
                || thread.timeline.is_none()
                || thread.catching_up
                || !self.baseline_topics.contains(&Topic::SessionEvents {
                    session_id: session_id.clone(),
                })
            {
                continue;
            }
            let Some(through) = self
                .index_replica
                .0
                .iter()
                .find(|meta| meta.id == *session_id)
                .map(|meta| meta.updated_at)
            else {
                continue;
            };
            let acknowledged = thread
                .read_acknowledged
                .max(self.settings_replica.last_visited.get(session_id).copied());
            if acknowledged.is_some_and(|at| at >= through) {
                continue;
            }
            thread.read_acknowledged = Some(through);
            acknowledgements.push((session_id.clone(), through));
        }
        for (session_id, through) in acknowledgements {
            self.dispatch(Command::MarkSessionRead {
                session_id,
                through,
            });
            self.local_settings_changed(cx);
        }
    }

    fn left_index(&self, status: &SessionStatus) -> bool {
        if status.draft {
            let deleted = self
                .removed_session
                .as_ref()
                .is_some_and(|removed| removed.id == status.session_id);
            return deleted
                || status.project_id.as_ref().is_some_and(|project_id| {
                    !self
                        .index_replica
                        .1
                        .iter()
                        .any(|project| project.id == *project_id)
                });
        }
        let unread = self.thread_meta(&status.session_id).is_none()
            && self.family_unread.contains(&status.session_id);
        !self.session_visible(&status.session_id) && !unread
    }

    pub(super) fn reconcile_destination(&mut self, cx: &mut ModelCx<Self>) {
        let left: Vec<String> = self
            .threads
            .iter()
            .filter(|(id, thread)| {
                thread.open
                    && thread
                        .status
                        .as_ref()
                        .is_some_and(|status| self.left_index(status))
                    && self.delivery_messages_for(Some(id), cx).is_empty()
            })
            .map(|(id, _)| id.clone())
            .collect();
        for session_id in left {
            let parent = self
                .index_replica
                .0
                .iter()
                .chain(&self.removed_session)
                .find(|meta| meta.id == session_id)
                .and_then(|meta| meta.parent_session_id.clone());
            match parent {
                Some(parent) => self.left_parents.insert(session_id.clone(), parent),
                None => self.left_parents.remove(&session_id),
            };
            self.close_thread(&session_id, cx);
        }
    }

    pub(crate) fn show_after_left(&mut self, session_id: &str, cx: &mut ModelCx<Self>) -> bool {
        let Some(parent) = self
            .left_parents
            .get(session_id)
            .filter(|parent| self.session_visible(parent))
            .cloned()
        else {
            return false;
        };
        self.place_thread(parent, Some(session_id.to_owned()), false, cx);
        true
    }

    fn restore_index_selection(&mut self, cx: &mut ModelCx<Self>) {
        for session_id in self.open_threads() {
            let visible = self
                .index_replica
                .0
                .iter()
                .any(|meta| meta.id == session_id)
                || self
                    .session_status_for(Some(&session_id), cx)
                    .is_some_and(|status| {
                        status.draft
                            && status.project_id.as_ref().is_some_and(|project| {
                                self.index_replica.1.iter().any(|p| &p.id == project)
                            })
                    });
            if visible
                && !self
                    .host
                    .subscribed_topics()
                    .contains(&Topic::SessionStatus {
                        session_id: session_id.clone(),
                    })
            {
                self.reopen_thread(&session_id, cx);
            } else if !visible && !self.scope.is_full() && !self.family_unread.contains(&session_id)
            {
                self.close_thread(&session_id, cx);
            }
        }
    }

    fn reopen_thread(&mut self, session_id: &str, cx: &mut ClientUi) {
        self.selection_moved_on();
        self.creation_request_generation = self.creation_request_generation.wrapping_add(1);
        self.draft_fallback_pending = false;
        self.open_thread(session_id, cx);
    }

    fn session_visible(&self, session_id: &str) -> bool {
        self.index_replica
            .0
            .iter()
            .any(|meta| meta.id == session_id && meta.archived_at.is_none())
    }

    pub(crate) fn default_project(&self) -> Option<Project> {
        let remembered = self.settings_replica.last_project_id.as_deref();
        self.index_replica
            .1
            .iter()
            .filter(|project| !project.quick_chat)
            .find(|project| Some(project.id.as_str()) == remembered)
            .or_else(|| {
                self.index_replica
                    .1
                    .iter()
                    .find(|project| !project.quick_chat)
            })
            .cloned()
    }

    pub(crate) fn open_fallback_draft(&mut self, cx: &mut ModelCx<Self>) {
        if self.draft_fallback_pending || self.view_only {
            return;
        }
        match self.default_project() {
            Some(project) => self.fall_back_to_draft(project.id, project.root, cx),
            None if self.scope.is_full() => self.fall_back_to_scratch_draft(cx),
            None => {}
        }
    }

    fn apply_conversation_event(&mut self, session_id: &str, event: &agent::AgentEvent) {
        let destination = ConversationDestination::Thread(session_id.to_string());
        let Some(ui) = self.conversation_ui.get_mut(&destination) else {
            return;
        };
        if matches!(
            event,
            agent::AgentEvent::TurnCompleted { .. } | agent::AgentEvent::RewindCompleted { .. }
        ) {
            ui.refresh_diff()
        }
    }

    pub fn threads_at_work(&self) -> usize {
        self.index_summary
            .activity
            .values()
            .filter(|activity| activity.at_work())
            .count()
    }

    pub fn github_repository(&self, session_id: &str, cx: &ClientUi) -> Option<String> {
        self.watched(Some(session_id), Part::Status, cx)
            .filter(|thread| thread.open)?
            .git
            .as_ref()?
            .status
            .as_ref()?
            .github_repository
            .clone()
    }

    pub fn thread_meta(&self, session_id: &str) -> Option<&SessionMeta> {
        self.index_replica
            .0
            .get(*self.index_positions.get(session_id)?)
    }

    pub(crate) fn thread_model_name(&self, session_id: &str, model: &str) -> Option<String> {
        let meta = self.thread_meta(session_id)?;
        self.profile_model_name(meta.provider, meta.profile_id.as_deref(), model)
    }

    pub(crate) fn profile_model_name(
        &self,
        provider: agent::ProviderKind,
        profile_id: Option<&str>,
        model: &str,
    ) -> Option<String> {
        self.profile_catalog(profile_id.unwrap_or(Settings::builtin_profile_id(provider)))
            .into_iter()
            .find(|spec| spec.id == model)
            .map(|spec| spec.display_name)
    }

    pub(crate) fn fork_source(&self, session_id: &str) -> Option<(String, Option<String>)> {
        let origin = self.thread_meta(session_id)?.fork_origin.as_ref()?;
        let source = self.thread_meta(&origin.thread_id);
        Some((
            source.map_or(origin.title.clone(), |source| source.title.clone()),
            source.map(|source| source.id.clone()),
        ))
    }

    fn reindex_sessions(&mut self) {
        self.index_positions = self
            .index_replica
            .0
            .iter()
            .enumerate()
            .map(|(position, meta)| (meta.id.clone(), position))
            .collect();
    }

    pub(crate) fn watched_threads(&self, session_id: &str) -> Vec<String> {
        let mut threads: Vec<String> = Vec::new();
        for id in self
            .thread_meta(session_id)
            .into_iter()
            .flat_map(|meta| &meta.control_watches)
            .flat_map(|watch| &watch.thread_ids)
        {
            if !threads.contains(id) {
                threads.push(id.clone());
            }
        }
        threads
    }

    pub fn pull_requests(
        &self,
        session_id: &str,
    ) -> &[tcode_core::pull_request::ThreadPullRequestLink] {
        if !self.space_reaches(|policy| policy.git_remote) {
            return &[];
        }
        self.thread_meta(session_id)
            .map_or(&[], |meta| meta.pull_requests.as_slice())
    }

    pub fn open_pull_request(
        &self,
        session_id: &str,
    ) -> Option<&tcode_core::pull_request::PullRequestKey> {
        self.open_pull_requests.get(session_id)
    }

    fn close_unshown_pull_requests(&mut self) {
        let open = std::mem::take(&mut self.open_pull_requests);
        self.open_pull_requests = open
            .into_iter()
            .filter(|(session_id, key)| {
                tcode_core::pull_request::shown(self.pull_requests(session_id), key)
            })
            .collect();
    }

    pub fn set_open_pull_request(
        &mut self,
        session_id: &str,
        key: Option<tcode_core::pull_request::PullRequestKey>,
        cx: &mut ModelCx<Self>,
    ) {
        let changed = match key {
            Some(key) => {
                self.open_pull_requests
                    .insert(session_id.to_owned(), key.clone())
                    != Some(key)
            }
            None => self.open_pull_requests.remove(session_id).is_some(),
        };
        if changed {
            cx.changed();
        }
    }

    fn conversation_ui_by_key(&self, key: &str) -> Option<&ConversationUiState> {
        self.conversation_ui
            .iter()
            .find_map(|(destination, ui)| (destination.preference_key() == key).then_some(ui))
    }

    pub(crate) fn right_panel_open_for_key(&self, key: &str) -> bool {
        self.conversation_ui_by_key(key)
            .is_some_and(|ui| ui.right_panel_open)
    }

    pub fn grouped_sessions(&self) -> Vec<ProjectGroup> {
        let mut groups = group_sessions(
            &self.index_replica.1,
            self.index_replica
                .0
                .iter()
                .filter(|meta| meta.archived_at.is_none()),
            self.settings_replica.project_sort,
            |project| {
                self.index_summary
                    .outside_updated_at
                    .get(&project.id)
                    .copied()
            },
        );
        for group in &mut groups {
            group.sessions.retain(tcode_core::thread_sort::in_roster);
            group
                .sessions
                .sort_by_key(|meta| std::cmp::Reverse(meta.updated_at));
        }
        groups
    }

    pub fn settings(&self) -> Settings {
        self.settings_replica.clone()
    }

    pub(crate) fn settings_ref(&self) -> &Settings {
        &self.settings_replica
    }

    pub(crate) fn thread_list_revision(&self) -> u64 {
        self.thread_list_revision
    }

    pub fn title_generating(&self, session_id: &str) -> bool {
        self.index_summary.title_generating.contains(session_id)
    }

    fn cached_index_fingerprint(&self) -> Option<String> {
        if !self.index_hydrated {
            return None;
        }
        let sessions: Vec<SessionMeta> = self
            .index_replica
            .0
            .iter()
            .filter(|meta| self.in_index(meta))
            .cloned()
            .collect();
        let listed: HashSet<&str> = sessions.iter().map(|meta| meta.id.as_str()).collect();
        let mut summary = self.index_summary.clone();
        summary
            .activity
            .retain(|id, _| listed.contains(id.as_str()));
        summary
            .worktree_shared
            .retain(|id| listed.contains(id.as_str()));
        tcode_protocol::index_fingerprint(&summary, &sessions, &self.index_replica.1).ok()
    }

    fn apply_index_summary(&mut self, summary: &IndexSummary, cx: &mut ModelCx<Self>) {
        let old = std::mem::replace(&mut self.index_summary, summary.clone());
        for (id, activity) in old.activity {
            if self.outside_index(&id) {
                self.index_summary.activity.entry(id).or_insert(activity);
            }
        }
        for id in old.worktree_shared {
            if self.outside_index(&id) {
                self.index_summary.worktree_shared.insert(id);
            }
        }
        if self.archived_holds.active()
            && self
                .archived_replica
                .as_ref()
                .is_none_or(|archived| archived.revision != summary.archived_revision)
            && self
                .archived_failure
                .as_ref()
                .is_none_or(|(revision, _)| *revision != summary.archived_revision)
        {
            self.load_archived_sessions(cx);
        }
    }

    fn load_archived_sessions(&mut self, cx: &mut ModelCx<Self>) {
        if self.archived_task.is_some() {
            return;
        }
        let host = self.host.clone();
        self.archived_task = Some(cx.spawn(async move |this, cx| {
            let result = host.query(Query::ArchivedSessions).await;
            let _ = this.update(cx, |store, cx| {
                store.archived_task = None;
                let failure = match result {
                    Ok(QueryResponse::ArchivedSessions(archived)) => {
                        if archived.revision < store.index_summary.archived_revision {
                            store.load_archived_sessions(cx);
                        } else {
                            store.archived_replica = Some(archived);
                        }
                        None
                    }
                    Ok(other) => Some(format!("unexpected response: {other:?}")),
                    Err(error) => Some(error.message),
                };
                store.archived_failure =
                    failure.map(|message| (store.index_summary.archived_revision, message));
                cx.changed();
            });
        }));
    }

    pub fn hold_archived_sessions(&mut self, cx: &mut ModelCx<Self>) {
        if self.archived_holds.hold() {
            self.load_archived_sessions(cx);
        }
    }

    pub fn release_archived_sessions(&mut self) {
        if self.archived_holds.release() {
            self.archived_replica = None;
            self.archived_failure = None;
            self.archived_task = None;
        }
    }

    pub fn archived_loading(&self) -> bool {
        self.archived_replica.is_none() && self.archived_failure.is_none()
    }

    pub fn archived_failure(&self) -> Option<&str> {
        self.archived_failure
            .as_ref()
            .map(|(_, message)| message.as_str())
    }

    pub fn archived_sessions(&self) -> &[SessionMeta] {
        self.archived_replica
            .as_ref()
            .map(|archived| archived.sessions.as_slice())
            .unwrap_or_default()
    }

    pub fn index_hydrated(&self) -> bool {
        self.index_hydrated
    }

    pub fn settings_hydrated(&self) -> bool {
        self.settings_hydrated
    }

    pub fn open_in_editor(&self, path: &std::path::Path) -> Option<Result<(), String>> {
        self.client_host.as_ref()?.open_in_editor(path)
    }

    pub fn attachment_link(&self) -> crate::attachments::TransferLink {
        use crate::attachments::TransferLink;
        if !self.is_remote() {
            return TransferLink::Local;
        }
        match self.connection_state() {
            tcode_client::ConnectionState::Connected { path }
            | tcode_client::ConnectionState::Syncing { path } => {
                path.map_or(TransferLink::Unknown, |path| match path.kind() {
                    tcode_protocol::PathKind::Lan => TransferLink::Lan,
                    tcode_protocol::PathKind::Tunnel => TransferLink::Tunnel,
                    tcode_protocol::PathKind::Relay { unmetered, .. } => {
                        TransferLink::Relay { unmetered }
                    }
                })
            }
            _ => TransferLink::Unknown,
        }
    }

    pub fn live_command_panel(&self) -> bool {
        !self.settings_replica.live_command_panel_disabled
    }

    pub fn shortens_long_commands(&self) -> bool {
        self.settings_replica.shorten_long_commands
    }

    pub fn provider_color(&self, meta: &SessionMeta) -> u32 {
        self.settings_replica
            .provider_color(&meta.provider_color_key())
    }

    pub fn archived_groups(&self) -> Vec<ProjectGroup> {
        let archived = self
            .archived_replica
            .as_ref()
            .map(|archived| archived.sessions.as_slice())
            .unwrap_or_default();
        let mut groups = group_sessions(
            &self.index_replica.1,
            archived,
            self.settings_replica.project_sort,
            |_| None,
        );
        for group in &mut groups {
            group
                .sessions
                .sort_by_key(|meta| std::cmp::Reverse(meta.archived_at));
        }
        groups.retain(|group| !group.sessions.is_empty());
        groups
    }

    pub fn project_sort(&self) -> ProjectSort {
        self.settings_replica.project_sort
    }

    pub fn flat_sessions(&self) -> Vec<SessionMeta> {
        let mut visible: Vec<_> = self
            .index_replica
            .0
            .iter()
            .filter(|meta| tcode_core::thread_sort::in_roster(meta))
            .cloned()
            .collect();
        tcode_core::thread_sort::sort_threads(&mut visible, |meta| self.standing(meta));
        visible
    }

    pub fn standing(&self, meta: &SessionMeta) -> tcode_core::thread_sort::Standing {
        let id = meta.id.as_str();
        tcode_core::thread_sort::Standing {
            attention: tcode_protocol::SessionActivity::attention(
                meta,
                self.activity(id),
                self.session_unread(id),
            ),
            last_activity_at: self
                .activity(id)
                .and_then(|activity| activity.last_activity_at),
        }
    }

    pub(crate) fn project(&self, id: &str) -> Option<&Project> {
        self.index_replica.1.iter().find(|project| project.id == id)
    }

    pub(crate) fn mentioned_project(&self, id: &str) -> Option<&Project> {
        tcode_core::project::mentioned_project(&self.index_replica.1, id)
    }

    pub fn last_project_id(&self) -> Option<&str> {
        self.settings_replica.last_project_id.as_deref()
    }

    pub fn projects(&self) -> Vec<Project> {
        self.regular_projects().cloned().collect()
    }

    fn regular_projects(&self) -> impl Iterator<Item = &Project> {
        self.index_replica
            .1
            .iter()
            .filter(|project| !project.quick_chat)
    }

    pub fn is_project_collapsed(&self, project_id: &str) -> bool {
        self.settings_replica
            .collapsed_projects
            .iter()
            .any(|id| id == project_id)
    }

    pub fn roster_row(&self, session_id: &str) -> String {
        let mut id = session_id.to_owned();
        for _ in 0..self.index_replica.0.len() {
            match self
                .thread_meta(&id)
                .and_then(|meta| meta.parent_session_id.clone())
            {
                Some(parent) => id = parent,
                None => break,
            }
        }
        id
    }

    activity_flags! {
        pub fn turn_running_for => working;
        pub fn settle_blocked_for => settle_blocked;
        pub fn failed_for => failed;
        pub fn pending_approval_for => waiting_for_approval;
        pub fn pending_user_input_for => waiting_for_input;
    }

    pub fn agent_status(&self, session_id: &str) -> Option<tcode_protocol::AgentStatus> {
        self.activity(session_id).and_then(|a| a.agent)
    }

    pub fn activity(&self, session_id: &str) -> Option<&tcode_protocol::SessionActivity> {
        self.index_summary.activity.get(session_id)
    }

    pub fn latest_activity(&self, session_id: &str) -> Option<tcode_core::session::LatestActivity> {
        self.activity(session_id)
            .and_then(|a| a.latest_activity.clone())
    }

    pub fn session_unread(&self, session_id: &str) -> bool {
        if !self.scope.is_full() || self.view_only {
            return self.thread_meta(session_id).is_some_and(|meta| {
                !meta.is_settled()
                    && meta.draft_text.is_none()
                    && self
                        .settings_replica
                        .last_visited
                        .get(session_id)
                        .copied()
                        .unwrap_or(0)
                        < meta.updated_at
            });
        }
        self.activity(session_id).is_some_and(|a| a.unread)
    }

    pub fn asking(&self, session_id: &str) -> &[tcode_protocol::SubagentAsking] {
        self.activity(session_id)
            .map(|a| a.asking.as_slice())
            .unwrap_or_default()
    }

    pub fn sidebar_sessions(&self) -> &[SessionMeta] {
        &self.index_replica.0
    }

    pub fn shell_window_title_for(&self, session_id: Option<&str>, cx: &ClientUi) -> String {
        if !self.scope.is_full() {
            return self.machine_label();
        }
        match self.thread_status(session_id, cx) {
            Some(status) if status.draft => tr_s!("chat.new_thread"),
            Some(status) => status.title.clone(),
            None => tr_s!("app.name"),
        }
    }

    pub(crate) fn preview_key_for(&self, session_id: &str, cx: &ClientUi) -> Option<String> {
        self.thread_status(Some(session_id), cx)
            .map(|status| Self::destination(status).preference_key())
    }

    pub(crate) fn preview_key_live(&self, key: &str) -> bool {
        self.thread_meta(key).is_some()
            || self.threads.values().any(|thread| {
                thread.open
                    && thread
                        .destination
                        .as_ref()
                        .is_some_and(|destination| destination.preference_key() == key)
            })
    }

    pub fn preview_browser_settings(&self) -> BrowserSettings {
        self.settings_replica.browser.clone()
    }

    pub fn project_ids(&self) -> Vec<String> {
        self.index_replica
            .1
            .iter()
            .map(|project| project.id.clone())
            .collect()
    }

    pub fn project_summary(&self, project_id: &str) -> Option<(String, usize)> {
        let project = self
            .index_replica
            .1
            .iter()
            .find(|project| project.id == project_id)?;
        let count = self
            .index_replica
            .0
            .iter()
            .filter(|meta| meta.project_id.as_deref() == Some(project_id))
            .count()
            + self
                .index_summary
                .archived_counts
                .get(project_id)
                .copied()
                .unwrap_or_default();
        Some((project.name.clone(), count))
    }

    pub fn project_root(&self, project_id: &str) -> Option<PathBuf> {
        self.index_replica
            .1
            .iter()
            .find(|project| project.id == project_id)
            .map(|project| project.root.clone())
    }

    pub(super) fn unavailable<T: 'static>(&self, cx: &mut ClientUi) -> Task<Result<T, String>> {
        cx.spawn(async |_| Err(tr_s!("member.unavailable")))
    }

    pub(crate) fn has_full_scope(&self) -> bool {
        self.scope.is_full() && self.baseline_topics.contains(&Topic::Scope)
    }

    query_intents! {
        #[guard(Self::has_full_scope)]
        pub(crate) fn usage_report(boundaries_ms: Vec<u64>) -> Task<Result<Box<tcode_protocol::UsageReport>, String>>
            => Query::UsageReport { boundaries_ms } => QueryResponse::UsageReport(report) => report, "usage-report";
        #[guard(Self::can_manage_host)]
        pub fn scan_external_history() -> Task<Result<tcode_protocol::ExternalHistory, String>>
            => Query::ScanExternalHistory => QueryResponse::ExternalHistory(recent) => recent, "external-history";
        #[guard(Self::can_manage_host)]
        pub fn browse_directories(path: String) -> Task<Result<tcode_protocol::DirectoryListing, String>>
            => Query::BrowseDirectories { path } => QueryResponse::Directories(listing) => listing, "directory";
    }

    pub fn watch_external_import(&self, project_id: &str) {
        if !self.may_operate() || !self.baseline_topics.contains(&Topic::Scope) {
            return;
        }
        if let Err(error) = self
            .host
            .subscribe(Subscription::new(Topic::ExternalImport {
                project_id: project_id.to_string(),
            }))
        {
            log::error!("failed to watch import status: {}", error.message);
        }
    }

    pub fn unwatch_external_import(&mut self, project_id: &str) {
        let _ = self
            .host
            .unsubscribe(Subscription::new(Topic::ExternalImport {
                project_id: project_id.to_string(),
            }));
        self.import_statuses.remove(project_id);
    }

    pub(crate) fn project_clones(&self) -> &[tcode_protocol::ProjectClone] {
        &self.project_clones
    }

    pub(crate) fn project_clone(&self, project_id: &str) -> Option<&tcode_protocol::ProjectClone> {
        self.project_clones
            .iter()
            .find(|clone| clone.project_id == project_id)
    }

    pub fn external_import_status(&self, project_id: &str) -> Option<&ExternalImportStatus> {
        self.import_statuses.get(project_id)?.as_ref()
    }

    pub fn start_external_import(
        &self,
        project_id: &str,
        threads: Vec<ExternalThread>,
        cx: &mut ClientUi,
    ) -> Task<Result<CommandResponse, ProtocolError>> {
        self.command(
            tcode_protocol::Command::StartExternalImport {
                project_id: project_id.to_string(),
                threads,
            },
            cx,
        )
    }

    pub fn search_session_content(
        &self,
        query: String,
        limit: u32,
        cx: &mut ClientUi,
    ) -> Task<SessionContentHits> {
        let host = self.host.clone();
        cx.spawn(async move |_| {
            let failed = |reason: String| SessionContentHits {
                hits: Vec::new(),
                truncated: false,
                unreadable: vec![reason],
            };
            match host
                .query(Query::SearchSessionContent { query, limit })
                .await
            {
                Ok(QueryResponse::SessionContentHits(found)) => found,
                Ok(other) => failed(format!("unexpected session-content response: {other:?}")),
                Err(error) => failed(error.message),
            }
        })
    }

    query_intents! {
        pub fn render_thread_export(session_id: String, format: tcode_protocol::ThreadExportFormat) -> Task<Result<Artifact, String>>
            => Query::RenderThreadExport { session_id, format } => QueryResponse::ThreadExport { bytes, suggested_name, mime } => Artifact { bytes, suggested_name, mime }, "thread-export";
        pub fn read_item_output(session_id: String, item_id: String) -> Task<Result<String, String>>
            => Query::ReadItemOutput { session_id, item_id } => QueryResponse::ItemOutput(output) => output, "item-output";
        #[guard(Self::has_full_scope)]
        pub fn computer_use_permissions() -> Task<Result<tcode_core::permissions::ComputerUsePermissions, String>>
            => Query::ComputerUsePermissions => QueryResponse::ComputerUsePermissions(status) => status, "computer-use permissions";
        #[guard(Self::can_manage_host)]
        pub fn hosting(action: tcode_protocol::HostingAction) -> Task<Result<tcode_protocol::HostingState, String>>
            => Query::Hosting { action } => QueryResponse::Hosting(state) => state, "hosting";
    }

    pub(crate) fn follow_hosting(&self, follow: bool) {
        let subscription = Subscription::new(Topic::Hosting);
        let _ = if follow {
            self.host.subscribe(subscription)
        } else {
            self.host.unsubscribe(subscription)
        };
    }

    pub(crate) fn hold_storage_migration(&mut self) {
        if self.storage_migration_holds.hold() {
            let _ = self
                .host
                .subscribe(Subscription::new(Topic::StorageMigration));
        }
    }

    pub(crate) fn release_storage_migration(&mut self) {
        if self.storage_migration_holds.release() {
            let _ = self
                .host
                .unsubscribe(Subscription::new(Topic::StorageMigration));
            self.storage_migration = None;
        }
    }

    pub(crate) fn storage_migration(&self) -> Option<&StorageMigration> {
        self.storage_migration.as_ref()
    }

    pub(crate) fn hold_disk_usage(&mut self) {
        if self.disk_usage_holds.hold() {
            let _ = self.host.subscribe(Subscription::new(Topic::DiskUsage));
        }
    }

    pub(crate) fn release_disk_usage(&mut self) {
        if self.disk_usage_holds.release() {
            let _ = self.host.unsubscribe(Subscription::new(Topic::DiskUsage));
            self.disk_usage = DiskUsageState::default();
        }
    }

    pub(crate) fn disk_usage(&self) -> &DiskUsageState {
        &self.disk_usage
    }

    pub(crate) fn measure_disk_usage(&mut self) {
        self.dispatch(Command::MeasureDiskUsage);
    }

    query_intents! {
        #[guard(Self::can_manage_host)]
        pub(crate) fn terminal_shells() -> Task<Result<tcode_protocol::TerminalShells, String>>
            => Query::TerminalShells => QueryResponse::TerminalShells(shells) => shells, "terminal shells";
        #[guard(Self::can_manage_host)]
        pub(crate) fn test_update_connection() -> Task<Result<(), String>>
            => Query::TestUpdateConnection => QueryResponse::UpdateConnectionVerified => (), "update connection";
        pub fn native_mcp_servers(profile_id: String) -> Task<Result<Vec<agent::NativeMcpServer>, String>>
            => Query::NativeMcpServers { profile_id } => QueryResponse::NativeMcpServers(servers) => servers, "MCP server";
        pub fn browse_plugins(profile_ids: Vec<String>, cwd: Option<PathBuf>, search: String, marketplace: Option<String>, limit: u32) -> Task<Result<tcode_protocol::PluginPage, String>>
            => Query::BrowsePlugins { profile_ids, cwd, search, marketplace, limit } => QueryResponse::Plugins(page) => page, "plugin";
        #[guard(Self::has_full_scope)]
        pub fn control_activity(limit: u32, filter: tcode_protocol::ControlActivityFilter) -> Task<Result<tcode_protocol::ControlActivityPage, String>>
            => Query::ControlActivity { limit, filter } => QueryResponse::ControlActivity(page) => page, "control activity";
        @io pub fn read_file_preview(path: PathBuf) -> Task<std::io::Result<Vec<u8>>>
            => Query::ReadFilePreview { path } => QueryResponse::FileBytes(bytes) => bytes, "file-bytes";
    }

    pub fn read_pull_request<T: 'static>(
        &self,
        session_id: String,
        key: tcode_core::pull_request::PullRequestKey,
        read: tcode_protocol::PullRequestRead,
        answer: impl FnOnce(tcode_protocol::PullRequestReadResponse) -> Option<T> + 'static,
        cx: &mut ClientUi,
    ) -> Task<Result<(T, u64), ProtocolError>> {
        let host = self.host.clone();
        cx.spawn(async move |_| {
            match host
                .query(Query::PullRequest {
                    session_id,
                    key,
                    read,
                })
                .await?
            {
                QueryResponse::PullRequest {
                    response,
                    fresh_for,
                } => answer(*response)
                    .map(|answer| (answer, fresh_for))
                    .ok_or_else(unexpected_pull_request_response),
                _ => Err(unexpected_pull_request_response()),
            }
        })
    }

    pub(crate) fn browse_icon_images(
        &self,
        directory: PathBuf,
        cx: &mut ClientUi,
    ) -> Task<Result<QueryResponse, ProtocolError>> {
        let host = self.host.clone();
        cx.spawn(async move |_| host.query(Query::BrowseIconImages { directory }).await)
    }

    pub(crate) fn set_project_icon(
        &self,
        project_id: String,
        path: Option<PathBuf>,
        cx: &mut ClientUi,
    ) -> Task<Result<tcode_protocol::CommandResponse, ProtocolError>> {
        if !self.may_operate() || !self.baseline_topics.contains(&Topic::Scope) {
            return cx.spawn(async |_| {
                Err(ProtocolError::out_of_scope(
                    "project icons are managed by the space owner",
                ))
            });
        }
        let host = self.host.clone();
        cx.spawn(async move |_| {
            let png = if let Some(path) = path {
                match host.query(Query::ReadIconImage { path }).await? {
                    QueryResponse::FileBytes(bytes) => Some(bytes),
                    _ => {
                        return Err(ProtocolError::new(
                            "invalid_image_response",
                            "Unexpected image response",
                        ));
                    }
                }
            } else {
                None
            };
            host.command(tcode_protocol::Command::SetProjectIcon { project_id, png })
                .await
        })
    }

    query_intents! {
        pub fn list_workspace_for(session_id: &str) -> Task<Result<tcode_protocol::WorkspaceListing, String>>
            => Query::ListActiveWorkspace { session_id: session_id.to_owned() } => QueryResponse::ActiveWorkspace(listing) => listing, "active-workspace";
        @io pub fn save_attachment_to_dir(dir: PathBuf, bytes: Vec<u8>, ext: String, name: Option<String>) -> Task<std::io::Result<PathBuf>>
            => Query::SaveAttachment { dir, bytes, ext, name } => QueryResponse::SavedAttachment(path) => path, "save-attachment";
        @io pub fn begin_upload(session_id: String, name: String, size: u64) -> Task<std::io::Result<PathBuf>>
            => Query::BeginUpload { session_id, name, size } => QueryResponse::UploadBegun(path) => path, "begin-upload";
        @io pub fn write_upload(session_id: String, path: PathBuf, offset: u64, bytes: Vec<u8>) -> Task<std::io::Result<()>>
            => Query::WriteUpload { session_id, path, offset, bytes } => QueryResponse::UploadWritten => (), "write-upload";
        @io pub fn discard_upload(session_id: String, path: PathBuf) -> Task<std::io::Result<()>>
            => Query::DiscardUpload { session_id, path } => QueryResponse::UploadDiscarded => (), "discard-upload";
        @io pub fn remove_user_file(path: PathBuf) -> Task<std::io::Result<()>>
            => Query::RemoveUserFile { path } => QueryResponse::UserFileRemoved => (), "remove-file";
    }
}

impl Drop for WorkspaceStore {
    fn drop(&mut self) {
        for subscription in self.host.subscriptions() {
            let _ = self.host.unsubscribe(subscription);
        }
        self.host.close();
    }
}

impl Emits<RuntimeEvent> for WorkspaceStore {}
pub(crate) fn unexpected_pull_request_response() -> ProtocolError {
    ProtocolError::new(
        "invalid_pull_request_response",
        "Unexpected pull request response",
    )
}

impl Emits<StoreChange> for WorkspaceStore {}
impl Emits<TerminalChange> for WorkspaceStore {}
impl Emits<ShowThread> for WorkspaceStore {}
impl Emits<tcode_protocol::EndedProjectMove> for WorkspaceStore {}
impl Emits<PreviewReleased> for WorkspaceStore {}
impl Emits<ConnectionState> for WorkspaceStore {}
impl Emits<tcode_protocol::HostingState> for WorkspaceStore {}

#[cfg(test)]
pub(crate) mod tests;

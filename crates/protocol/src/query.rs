use std::path::PathBuf;

use agent::FileChange;
use serde::{Deserialize, Serialize};
pub use tcode_core::control::{AgentAccess, AgentGrant, AgentScope, ModelGrant};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlActivityFilter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

impl ControlActivityFilter {
    pub fn matches(&self, entry: &crate::ControlActivityEntry) -> bool {
        self.thread_id.as_ref().is_none_or(|thread| {
            entry.target_thread_id == *thread || entry.action.actor_thread_id == *thread
        }) && self
            .action
            .as_ref()
            .is_none_or(|action| entry.action.action == *action)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlActivityThread {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlActivityPage {
    pub entries: Vec<crate::ControlActivityEntry>,
    pub total: u32,
    pub threads: Vec<ControlActivityThread>,
    pub actions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum Query {
    Hosting {
        action: HostingAction,
    },
    ComputerUsePermissions,
    Ping,
    SessionHistoryPage {
        session_id: String,
        before: u64,
        limit: u32,
    },
    ListActiveWorkspace {
        session_id: String,
    },
    ScanExternalHistory,
    GenerateCommitMessage {
        session_id: String,
        included: Option<Vec<String>>,
    },
    LoadGitDiff {
        cwd: PathBuf,
        scope: GitDiffScope,
        base: Option<String>,
        ignore_whitespace: bool,
    },
    BrowseIconImages {
        directory: PathBuf,
    },
    BrowseDirectories {
        path: String,
    },
    ReadIconImage {
        path: PathBuf,
    },
    ReadImagePreview {
        path: PathBuf,
        pixels: u32,
        cover: bool,
    },
    ReadProjectIcon {
        project_id: String,
        pixels: u32,
    },
    ReadFileBytes {
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_bytes: Option<u64>,
    },
    ReadFilePreview {
        path: PathBuf,
    },
    SaveAttachment {
        dir: PathBuf,
        #[serde(with = "crate::wire::base64_bytes")]
        bytes: Vec<u8>,
        ext: String,
    },
    RemoveUserFile {
        path: PathBuf,
    },
    BeginUpload {
        session_id: String,
        name: String,
        size: u64,
    },
    WriteUpload {
        session_id: String,
        path: PathBuf,
        offset: u64,
        #[serde(with = "crate::wire::base64_bytes")]
        bytes: Vec<u8>,
    },
    DiscardUpload {
        session_id: String,
        path: PathBuf,
    },
    RenderThreadExport {
        session_id: String,
        format: crate::ThreadExportFormat,
    },
    SearchSessionContent {
        query: String,
        limit: u32,
    },
    ReadItemOutput {
        session_id: String,
        item_id: String,
    },
    ThreadAnchorTurn {
        session_id: String,
        position: u64,
    },
    ThreadTurnMarks {
        session_id: String,
    },
    ReadItemImage {
        session_id: String,
        item_id: String,
        image_index: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_bytes: Option<u64>,
    },
    ReadItemImagePreview {
        session_id: String,
        item_id: String,
        image_index: usize,
        width: u32,
        height: u32,
    },
    ArchivedSessions,
    SettledSessions {
        scope: crate::SettledScope,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<crate::SettledCursor>,
        limit: u32,
    },
    FindSettledSessions {
        query: String,
        limit: u32,
    },
    ThreadFamily {
        session_id: String,
    },
    ControlActivity {
        limit: u32,
        filter: ControlActivityFilter,
    },
    CollaborationTemplates,
    NativeMcpServers {
        profile_id: String,
    },
    PullRequest {
        session_id: String,
        key: tcode_core::pull_request::PullRequestKey,
        read: crate::PullRequestRead,
    },
    Machine(crate::MachineRequest),
    ProjectMovePreview {
        project_id: String,
        machine: String,
    },
    MovedThread {
        thread_id: String,
    },
}

pub const MAX_STORED_OUTPUT_COLS: u16 = 400;

pub const STORED_OUTPUT_ROWS: u16 = 32;

pub const MAX_THREAD_EXPORT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum QueryResponse {
    Hosting(HostingState),
    ComputerUsePermissions(tcode_core::permissions::ComputerUsePermissions),
    Pong,
    SessionHistoryPage {
        records: Vec<tcode_core::session::StoredEvent>,
        from: u64,
        end: u64,
        truncated: bool,
    },
    ActiveWorkspace(WorkspaceListing),
    IconImages {
        directory: PathBuf,
        parent: Option<PathBuf>,
        entries: Vec<IconImageEntry>,
    },
    Directories(DirectoryListing),
    ExternalHistory(ExternalHistory),
    CommitMessage(String),
    GitDiff(GitDiffResult),
    FileBytes(#[serde(with = "crate::wire::base64_bytes")] Vec<u8>),
    SavedAttachment(PathBuf),
    UserFileRemoved,
    UploadBegun(PathBuf),
    UploadWritten,
    UploadDiscarded,
    ThreadExport {
        #[serde(with = "crate::wire::base64_bytes")]
        bytes: Vec<u8>,
        suggested_name: String,
        mime: String,
    },
    SessionContentHits(SessionContentHits),
    ItemOutput(String),
    ThreadAnchorTurn(Option<usize>),
    ThreadTurnMarks(Vec<tcode_core::turn_marks::TurnMark>),
    ArchivedSessions(crate::ArchivedSessions),
    SettledSessions(crate::SessionPage),
    ThreadFamily(crate::SessionPage),
    ControlActivity(ControlActivityPage),
    CollaborationTemplates(tcode_core::collaboration::Templates),
    NativeMcpServers(Vec<agent::NativeMcpServer>),
    PullRequest {
        response: Box<crate::PullRequestReadResponse>,
        fresh_for: u64,
    },
    Machine(crate::MachineResponse),
    ProjectMovePreview(crate::ProjectMovePreview),
    MovedThread(Option<String>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionContentHits {
    pub hits: Vec<SessionSearchHit>,
    pub truncated: bool,
    pub unreadable: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSearchHit {
    pub session_id: String,
    pub session_title: String,
    pub entry_id: String,
    pub turn: usize,
    pub snippet: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitDiffScope {
    WorkingTree,
    Branch,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitFileText {
    pub old: Option<String>,
    pub new: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitDiffResult {
    pub changes: Vec<FileChange>,
    pub texts: Vec<GitFileText>,
    pub truncated: bool,
    pub error: Option<String>,
    pub branches: Vec<String>,
    pub base: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryListing {
    pub directory: PathBuf,
    pub parent: Option<PathBuf>,
    pub home: Option<PathBuf>,
    pub entries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconImageEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceListing {
    pub entries: Vec<PathEntry>,
    pub truncated: bool,
    pub unreadable: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathEntry {
    pub rel_path: String,
    pub basename: String,
    pub parent: String,
    pub is_dir: bool,
}

impl PathEntry {
    pub fn from_rel(rel_path: String, is_dir: bool) -> Self {
        let (parent, basename) = match rel_path.rfind('/') {
            Some(i) => (rel_path[..i].to_string(), rel_path[i + 1..].to_string()),
            None => (String::new(), rel_path.clone()),
        };
        Self {
            rel_path,
            basename,
            parent,
            is_dir,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceTool {
    ClaudeCode,
    ClaudeDesktop,
    ClaudeAgentSdk,
    T3Code,
    CodexCli,
    CodexDesktop,
}

impl SourceTool {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::ClaudeDesktop => "Claude Desktop",
            Self::ClaudeAgentSdk => "Claude Agent SDK",
            Self::T3Code => "T3 Code",
            Self::CodexCli => "Codex CLI",
            Self::CodexDesktop => "Codex Desktop",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalThread {
    pub source: SourceTool,
    pub file: PathBuf,
    pub external_id: String,
    pub title_hint: Option<String>,
    pub last_active_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalHistory {
    pub dirs: Vec<RecentDir>,
    pub unreadable: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentDir {
    pub path: PathBuf,
    pub last_active_ms: u64,
    pub threads: Vec<ExternalThread>,
}

pub const SESSION_HISTORY_RECORDS: usize = 200;
pub const SESSION_WINDOW_BYTES: usize = 512 * 1024;
pub const OUTPUT_PREVIEW_BYTES: usize = 4 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum HostingAction {
    State,
    SetEnabled(bool),
    NewInvitation,
    RevokeDevice(String),
    Spaces(SpaceAction),
    Group(GroupAction),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum GroupAction {
    Create {
        name: String,
    },
    Join {
        link: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        address: Option<String>,
    },
    Leave,
    RemoveMachine(String),
    Admit(String),
    SetLabel {
        machine: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    SetAcceptThreads(bool),
    SetAcceptProjects(bool),
    SetDeviceAccess(GroupDeviceAccess),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupDeviceAccess {
    #[default]
    Operate,
    View,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupInfo {
    pub id: String,
    pub name: String,
    pub machines: Vec<GroupMachineInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub declined: Vec<HostedDevice>,
    pub accept_threads: bool,
    pub accept_projects: bool,
    pub device_access: GroupDeviceAccess,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMachineInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub this_machine: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepts_threads: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepts_projects: Option<bool>,
}

impl GroupMachineInfo {
    pub fn title(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum SpaceAction {
    Create {
        name: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
    SetProjects {
        id: String,
        project_ids: Vec<String>,
    },
    RegenerateLink {
        id: String,
    },
    SetLinkEnabled {
        id: String,
        enabled: bool,
    },
    MoveMember {
        device_id: String,
        space_id: String,
    },
    RemoveMember {
        device_id: String,
        regenerate_link: bool,
    },
    SetPolicy {
        id: String,
        policy: SpacePolicy,
    },
    SetHiddenFromThreads {
        id: String,
        hidden: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceInfo {
    pub id: String,
    pub name: String,
    pub created_unix: u64,
    pub project_ids: Vec<String>,
    pub link: Option<String>,
    pub link_enabled: bool,
    pub link_dead: bool,
    pub members: Vec<HostedDevice>,
    pub policy: SpacePolicy,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden_from_threads: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpacePolicy {
    pub agents: AgentScope,
    pub approval: SpaceApproval,
    pub terminals: bool,
    pub git_remote: bool,
    pub preview: bool,
    pub computer_use: bool,
    pub editor: bool,
}

impl SpacePolicy {
    pub fn unrestricted() -> Self {
        Self {
            agents: AgentScope::Every,
            approval: SpaceApproval::Any,
            terminals: true,
            git_remote: true,
            preview: false,
            computer_use: true,
            editor: false,
        }
    }

    pub fn new_space() -> Self {
        Self {
            agents: AgentScope::Only(Vec::new()),
            approval: SpaceApproval::NoUnrestricted,
            terminals: false,
            git_remote: false,
            preview: false,
            computer_use: false,
            editor: false,
        }
    }

    pub fn agent(&self, profile_id: &str) -> Option<AgentAccess<'_>> {
        self.agents.agent(profile_id)
    }

    pub fn allows_provider(&self, provider: agent::ProviderKind) -> bool {
        self.allows_class(agent::ApprovalClass::Unrestricted)
            || match agent::permission_control(provider) {
                Some(agent::OptionDescriptor::Select { options, .. }) => {
                    options.iter().any(|option| {
                        option
                            .approval
                            .is_some_and(|class| self.allows_class(class))
                    })
                }
                _ => false,
            }
    }

    pub fn allows_class(&self, class: agent::ApprovalClass) -> bool {
        match self.approval {
            SpaceApproval::Any => true,
            SpaceApproval::NoUnrestricted => class != agent::ApprovalClass::Unrestricted,
            SpaceApproval::ReviewedOnly => class == agent::ApprovalClass::Reviewed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpaceApproval {
    Any,
    NoUnrestricted,
    ReviewedOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum DeviceAccess {
    #[default]
    Full,
    Space {
        space_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostingState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_space_id: Option<String>,
    pub enabled: bool,
    pub expires_in_secs: u64,
    pub host_id: String,
    pub host_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite: Option<String>,
    pub devices: Vec<HostedDevice>,
    pub spaces: Vec<SpaceInfo>,
    pub traverse: Vec<TraverseSourceStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<GroupInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraverseSourceStatus {
    pub source: String,
    pub manifest: TraverseManifestStatus,
    pub relays: Vec<TraverseRelayStatus>,
    pub lookups: Vec<TraverseLookupStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraverseManifestStatus {
    pub state: TraverseManifestState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraverseManifestState {
    Live,
    Cached,
    Bundled,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraverseRelayStatus {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub home: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraverseLookupStatus {
    pub url: String,
    pub state: TraverseLookupState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_unix: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraverseLookupState {
    Pending,
    Ok,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostedDevice {
    pub access: DeviceAccess,
    pub id: String,
    pub name: String,
    pub created_unix: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathInfo {
    pub direct: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lan: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub probing_direct: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathKind<'a> {
    Lan,
    Tunnel,
    Relay { url: Option<&'a str> },
}

impl PathInfo {
    pub fn kind(&self) -> PathKind<'_> {
        match (self.direct, self.lan) {
            (true, true) => PathKind::Lan,
            (true, false) => PathKind::Tunnel,
            (false, _) => PathKind::Relay {
                url: self.relay.as_deref(),
            },
        }
    }
}

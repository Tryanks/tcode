use std::path::PathBuf;

use agent::FileChange;
pub use tcode_core::control::{AgentAccess, AgentGrant, AgentScope, ModelGrant};

pub const SESSION_HISTORY_RECORDS: usize = 2000;
pub const SESSION_WINDOW_BYTES: usize = 512 * 1024;
pub const OUTPUT_PREVIEW_BYTES: usize = 4 * 1024;
pub const MAX_STORED_OUTPUT_COLS: u16 = 400;
pub const STORED_OUTPUT_ROWS: u16 = 32;
pub const MAX_THREAD_EXPORT_BYTES: usize = 8 * 1024 * 1024;

crate::wire::wire_types! {
    pub struct ControlActivityFilter @default { ? pub thread_id: String, ? pub action: String }
    pub struct ControlActivityThread { pub id: String, pub title: String }
    pub struct ControlActivityPage @default { pub entries: Vec<crate::ControlActivityEntry>, pub total: u32, pub threads: Vec<ControlActivityThread>, pub actions: Vec<String> }
    pub enum Query @tagged {
        Hosting { action: HostingAction },
        ComputerUsePermissions,
        Ping,
        TestUpdateConnection,
        TerminalShells,
        SessionHistoryPage { session_id: String, before: u64, limit: u32 },
        ListActiveWorkspace { session_id: String },
        ScanExternalHistory,
        UsageReport { boundaries_ms: Vec<u64> },
        GenerateCommitMessage { session_id: String, included: Option<Vec<String>> },
        LoadGitDiff { cwd: PathBuf, scope: GitDiffScope, base: Option<String>, ignore_whitespace: bool },
        BrowseIconImages { directory: PathBuf },
        BrowseDirectories { path: String },
        ReadIconImage { path: PathBuf },
        ReadImagePreview { path: PathBuf, pixels: u32, cover: bool },
        ReadProjectIcon { project_id: String, pixels: u32 },
        ReadFileBytes { path: PathBuf, ? max_bytes: u64 },
        ReadFilePreview { path: PathBuf },
        SaveAttachment { dir: PathBuf, #[serde(with = "crate::wire::base64_bytes")] bytes: Vec<u8>, ext: String, ? name: String },
        RemoveUserFile { path: PathBuf },
        BeginUpload { session_id: String, name: String, size: u64 },
        WriteUpload { session_id: String, path: PathBuf, offset: u64, #[serde(with = "crate::wire::base64_bytes")] bytes: Vec<u8> },
        DiscardUpload { session_id: String, path: PathBuf },
        RenderThreadExport { session_id: String, format: crate::ThreadExportFormat },
        SearchSessionContent { query: String, limit: u32 },
        ReadItemOutput { session_id: String, item_id: String },
        ThreadAnchorTurn { session_id: String, position: u64 },
        ThreadTurnMarks { session_id: String },
        ThreadMessages { session_id: String, query: String },
        ReadItemImage { session_id: String, item_id: String, image_index: usize, ? max_bytes: u64 },
        ReadItemImagePreview { session_id: String, item_id: String, image_index: usize, width: u32, height: u32 },
        ArchivedSessions,
        SettledSessions { scope: crate::SettledScope, ? before: crate::SettledCursor, limit: u32 },
        FindSettledSessions { query: String, limit: u32 },
        ThreadFamily { session_id: String },
        ControlActivity { limit: u32, filter: ControlActivityFilter },
        CollaborationTemplates,
        NativeMcpServers { profile_id: String },
        BrowsePlugins { profile_ids: Vec<String>, cwd: Option<PathBuf>, search: String, marketplace: Option<String>, limit: u32 },
        PullRequest { session_id: String, key: tcode_core::pull_request::PullRequestKey, read: crate::PullRequestRead },
        Machine(crate::MachineRequest),
        ProjectMovePreview { project_id: String, machine: String },
        MovedThread { thread_id: String },
        UpdateTo(crate::UpdateRequest),
        UpdateMachine { machine: String, request: crate::UpdateRequest },
    }
    pub enum QueryResponse @tagged @part {
        Hosting(HostingState),
        ComputerUsePermissions(tcode_core::permissions::ComputerUsePermissions),
        Pong,
        UpdateConnectionVerified,
        TerminalShells(TerminalShells),
        SessionHistoryPage { #[serde(deserialize_with = "crate::wire::records")] records: Vec<tcode_core::session::StoredEvent>, from: u64, end: u64, truncated: bool },
        ActiveWorkspace(WorkspaceListing),
        IconImages { directory: PathBuf, parent: Option<PathBuf>, entries: Vec<IconImageEntry> },
        Directories(DirectoryListing),
        ExternalHistory(ExternalHistory),
        UsageReport(Box<crate::UsageReport>),
        CommitMessage(String),
        GitDiff(GitDiffResult),
        FileBytes(#[serde(with = "crate::wire::base64_bytes")] Vec<u8>),
        SavedAttachment(PathBuf),
        UserFileRemoved,
        UploadBegun(PathBuf),
        UploadWritten,
        UploadDiscarded,
        ThreadExport { #[serde(with = "crate::wire::base64_bytes")] bytes: Vec<u8>, suggested_name: String, mime: String },
        SessionContentHits(SessionContentHits),
        ItemOutput(String),
        ThreadAnchorTurn(Option<usize>),
        ThreadTurnMarks(Vec<tcode_core::turn_marks::TurnMark>),
        ThreadMessages(Vec<MessageMark>),
        ArchivedSessions(crate::ArchivedSessions),
        SettledSessions(crate::SessionPage),
        ThreadFamily(crate::SessionPage),
        ControlActivity(ControlActivityPage),
        CollaborationTemplates(tcode_core::collaboration::Templates),
        NativeMcpServers(Vec<agent::NativeMcpServer>),
        Plugins(PluginPage),
        PullRequest { response: Box<crate::PullRequestReadResponse>, fresh_for: u64 },
        Machine(crate::MachineResponse),
        ProjectMovePreview(crate::ProjectMovePreview),
        MovedThread(Option<String>),
        Update(crate::UpdateReply),
    }
    pub struct TerminalShells { pub automatic: String, pub choices: Vec<String> }
    pub struct PluginPage @default { pub offers: Vec<PluginOffer>, pub matched: u32, pub total: u32, pub marketplaces: Vec<PluginMarketplaceCount> }
    pub struct PluginOffer { pub entry: agent::ProviderPluginEntry, pub accounts: Vec<PluginOfferAccount> }
    pub struct PluginOfferAccount { pub profile_id: String, pub installed: bool, pub installs: Vec<agent::PluginScope> }
    pub struct PluginMarketplaceCount { pub name: String, pub count: u32 }
    pub struct MessageMark { pub number: usize, pub turn: usize, pub entry_id: String, pub ts: Option<u64>, pub text: String, pub attachments: usize }
    pub struct SessionContentHits @default { pub hits: Vec<SessionSearchHit>, pub truncated: bool, pub unreadable: Vec<String> }
    pub struct SessionSearchHit { pub session_id: String, pub session_title: String, pub entry_id: String, pub turn: usize, pub snippet: String }
    pub enum GitDiffScope @copy @hash @snake { WorkingTree, Branch }
    pub struct GitFileText @default { pub old: Option<String>, pub new: Option<String> }
    pub struct GitDiffResult @default { pub changes: Vec<FileChange>, pub texts: Vec<GitFileText>, pub truncated: bool, pub error: Option<String>, pub branches: Vec<String>, pub base: Option<String> }
    pub struct DirectoryListing { pub directory: PathBuf, pub parent: Option<PathBuf>, pub entries: Vec<String> }
    pub struct IconImageEntry { pub path: PathBuf, pub name: String, pub is_dir: bool }
    pub struct WorkspaceListing { pub entries: Vec<PathEntry>, pub truncated: bool, pub unreadable: Vec<String> }
    pub struct PathEntry { pub rel_path: String, pub basename: String, pub parent: String, pub is_dir: bool }
    pub enum SourceTool @copy @hash @snake { ClaudeCode, ClaudeDesktop, ClaudeAgentSdk, T3Code, CodexCli, CodexDesktop }
    pub struct ExternalThread { pub source: SourceTool, pub file: PathBuf, pub external_id: String, pub title_hint: Option<String>, pub last_active_ms: u64, ? pub profile_id: String }
    pub struct ExternalHistory @default { pub dirs: Vec<RecentDir>, pub unreadable: Vec<String> }
    pub struct RecentDir { pub path: PathBuf, pub last_active_ms: u64, pub threads: Vec<ExternalThread> }
    pub enum HostingAction @tagged {
        State, SetEnabled(bool), NewInvitation, RevokeDevice(String), Spaces(SpaceAction), Group(GroupAction),
        InGroup { group: String, action: GroupAction }, SetAccess(MachineRoles), RevokeInvitation,
        Link { link: String, ? address: String },
    }
    pub enum GroupAction @tagged {
        Create { name: String },
        Join { link: String, ? address: String, ? access: GroupAccess },
        Leave, RemoveMachine(String), Admit(String),
        SetLabel { machine: String, ? label: String },
        SetAcceptThreads(bool), SetAcceptProjects(bool), SetAcceptUpdates(bool), SetDeviceAccess(GroupDeviceAccess),
        SetInbound(Inbound), SetListed(bool), SetViewOnly(bool), SetInvisible(bool),
        RemoveMachineAndDevices { machine: String, * devices: String },
        SetAccess(GroupAccess), Rename { name: String }, SetIcon { machine: String, ? icon: String },
        NewInvitation, RevokeInvitation, Promote { name: String }, RemoveDevice(String),
    }
    pub enum GroupDeviceAccess @copy @default @snake { #[default] Operate, View, None }
    #[derive(PartialOrd, Ord)]
    pub enum Inbound @copy @default @snake { #[default] Off, ReadOnly, Dispatch, All }
    pub enum Hidden @copy @snake { No, FromDevices, FromGroup }
    pub struct MachineRoles @copy @default { ~ pub inbound: Inbound, ! pub listed: bool, ! pub accept_projects: bool, ! pub view_only: bool, ! pub accept_updates: bool, ! pub invisible: bool }
    pub enum GroupChoice @copy @default @snake { #[default] Follow, Closed, Custom }
    pub struct GroupAccess @copy @default { ~ pub choice: GroupChoice, ? pub custom: MachineRoles }
    pub struct GroupInvitation { pub url: String, pub expires_in_secs: u64, pub by: String }
    pub struct OwnInterfaces @copy @default { ! pub window: bool, ! pub browser: bool }
    pub struct GroupInfo { pub id: String, pub name: String, pub machines: Vec<GroupMachineInfo>, * pub declined: HostedDevice, pub accept_threads: bool, pub accept_projects: bool, pub accept_updates: bool, pub device_access: GroupDeviceAccess, * pub devices: GroupDeviceInfo, ! pub direct: bool, ? pub access: GroupAccess, ? pub invitation: GroupInvitation }
    pub struct GroupMachineInfo { pub id: String, pub name: String, ! pub this_machine: bool, ? pub label: String, ? pub accepts_threads: bool, ? pub accepts_projects: bool, ? pub accepts_updates: bool, ? pub version: crate::BuildVersion, ? pub inbound: Inbound, ? pub hidden: Hidden, ? pub icon: String, ? pub device_access: GroupDeviceAccess }
    pub struct GroupDeviceInfo { pub id: String, pub name: String, ? pub platform: String, ? pub brought_by: String, ! pub window: bool }
    pub enum SpaceAction @tagged {
        Create { name: String }, Rename { id: String, name: String }, Delete { id: String },
        SetProjects { id: String, project_ids: Vec<String> }, RegenerateLink { id: String },
        SetLinkEnabled { id: String, enabled: bool }, MoveMember { device_id: String, space_id: String },
        RemoveMember { device_id: String, regenerate_link: bool }, SetPolicy { id: String, policy: SpacePolicy },
        SetHiddenFromThreads { id: String, hidden: bool },
    }
    pub struct SpaceInfo { pub id: String, pub name: String, pub created_unix: u64, pub project_ids: Vec<String>, pub link: Option<String>, pub link_enabled: bool, pub link_dead: bool, pub members: Vec<HostedDevice>, pub policy: SpacePolicy, ! pub hidden_from_threads: bool }
    pub struct SpacePolicy { pub agents: AgentScope, pub approval: SpaceApproval, pub terminals: bool, pub git_remote: bool, pub preview: bool, pub computer_use: bool, pub editor: bool }
    pub enum SpaceApproval @copy @snake { Any, NoUnrestricted, ReviewedOnly }
    pub enum DeviceAccess @default @tagged { #[default] Full, Space { space_id: String } }
    pub struct HostingState { ? pub created_space_id: String, pub enabled: bool, pub expires_in_secs: u64, pub host_id: String, pub host_name: String, ? pub invite: String, pub devices: Vec<HostedDevice>, pub spaces: Vec<SpaceInfo>, pub traverse: Vec<TraverseSourceStatus>, ? pub group: GroupInfo, ? pub roles: MachineRoles, ? pub own_interfaces: OwnInterfaces, * pub groups: GroupInfo }
    pub struct TraverseSourceStatus { pub source: String, pub manifest: TraverseManifestStatus, pub relays: Vec<TraverseRelayStatus>, pub lookups: Vec<TraverseLookupStatus> }
    pub struct TraverseManifestStatus { pub state: TraverseManifestState, ? pub fetched_unix: u64, ? pub error: String }
    pub enum TraverseManifestState @copy @snake { Live, Cached, Bundled, Failed }
    pub struct TraverseRelayStatus { pub url: String, ? pub region: String, ? pub latency_ms: u32, ! pub home: bool, ? pub error: String }
    pub struct TraverseLookupStatus { pub url: String, pub state: TraverseLookupState, ? pub checked_unix: u64, ? pub error: String }
    pub enum TraverseLookupState @copy @snake { Pending, Ok, Failed }
    pub struct HostedDevice { pub access: DeviceAccess, pub id: String, pub name: String, pub created_unix: u64, ? pub platform: String, ? pub path: PathInfo, ? pub app_version: String, ? pub protocol_version: u32 }
    pub struct PathInfo { pub direct: bool, ? pub relay: String, ! pub lan: bool, ! pub probing_direct: bool, ! pub unmetered: bool }
}

impl MachineRoles {
    pub fn fresh() -> Self {
        Self {
            inbound: Inbound::All,
            listed: true,
            accept_projects: true,
            view_only: false,
            accept_updates: true,
            invisible: false,
        }
    }

    pub fn effective_inbound(&self) -> Inbound {
        if self.invisible {
            Inbound::Off
        } else {
            self.inbound
        }
    }

    pub fn takes_projects(&self) -> bool {
        self.accept_projects && !self.invisible
    }

    pub fn remote_updates(&self) -> bool {
        self.accept_updates && !self.invisible && !self.view_only
    }

    pub fn takes_threads(&self) -> bool {
        matches!(self.effective_inbound(), Inbound::Dispatch | Inbound::All)
    }

    pub fn towards(self, access: GroupAccess) -> MachineRoles {
        match access.choice {
            GroupChoice::Follow => self,
            GroupChoice::Closed => Self {
                invisible: true,
                ..self
            },
            GroupChoice::Custom => Self {
                invisible: false,
                ..access.custom.unwrap_or(self)
            },
        }
    }

    pub fn most_open(self, other: MachineRoles) -> MachineRoles {
        match (self.invisible, other.invisible) {
            (true, false) => return other,
            (false, true) => return self,
            _ => {}
        }
        Self {
            inbound: self.inbound.max(other.inbound),
            listed: self.listed || other.listed,
            accept_projects: self.accept_projects || other.accept_projects,
            view_only: self.view_only && other.view_only,
            accept_updates: self.accept_updates || other.accept_updates,
            invisible: self.invisible,
        }
    }

    pub fn hidden(&self) -> Hidden {
        match (self.invisible, self.listed) {
            (true, _) => Hidden::FromGroup,
            (false, false) => Hidden::FromDevices,
            (false, true) => Hidden::No,
        }
    }

    pub fn device_access(&self) -> GroupDeviceAccess {
        match (self.invisible, self.view_only) {
            (true, _) => GroupDeviceAccess::None,
            (false, true) => GroupDeviceAccess::View,
            (false, false) => GroupDeviceAccess::Operate,
        }
    }
}

impl OwnInterfaces {
    pub fn any(&self) -> bool {
        self.window || self.browser
    }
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

impl GroupMachineInfo {
    pub fn title(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathKind<'a> {
    Lan,
    Tunnel,
    Relay {
        url: Option<&'a str>,
        unmetered: bool,
    },
}

impl PathInfo {
    pub fn kind(&self) -> PathKind<'_> {
        match (self.direct, self.lan) {
            (true, true) => PathKind::Lan,
            (true, false) => PathKind::Tunnel,
            (false, _) => PathKind::Relay {
                url: self.relay.as_deref(),
                unmetered: self.unmetered,
            },
        }
    }
}

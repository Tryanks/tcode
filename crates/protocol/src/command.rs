use std::path::PathBuf;

use agent::{ApprovalDecision, PluginScope, ProviderKind, RewindMode};
use serde::{Deserialize, Serialize};
use tcode_core::{
    acp::AcpAgentPatch,
    git::GitAction,
    session::ReviewComment,
    settings::ProfileSettingsPatch,
    ui::{TerminalSplitDirection, WorkspaceMode},
};

pub use tcode_core::settings::SettingsPatch;

use crate::{ExternalThread, RuntimeOperationId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSelection {
    pub line_start: usize,
    pub line_end: usize,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadExportFormat {
    Jsonl,
    Markdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnDue {
    /// This many seconds after the host takes the command in.
    AfterSecs(u64),
    AtUnixSecs(u64),
}

/// A backend mutation requested by a client.
///
/// Variants correspond to serializable `AppState` mutations used by the UI.
/// UI-only consuming selectors are intentionally absent.
#[allow(clippy::large_enum_variant)] // Wire DTOs preserve direct, typed payload fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum Command {
    TerminalInput {
        terminal_id: u64,
        #[serde(with = "crate::wire::base64_bytes")]
        bytes: Vec<u8>,
    },
    ResizeTerminal {
        terminal_id: u64,
        cols: u16,
        rows: u16,
        cell_width: u16,
        cell_height: u16,
    },
    ClearTerminal {
        terminal_id: u64,
    },
    PreviewReply {
        request_id: u64,
        response: Result<crate::PreviewResponse, String>,
    },
    /// Render `session_id`'s preview on the client subscribed to
    /// [`crate::Topic::Preview`] as `client_id`. With `take_over`, the
    /// rendering client, if any, lets its page go; without it, only a thread
    /// that no attached client renders comes here.
    ShowPreviewHere {
        session_id: String,
        client_id: String,
        take_over: bool,
    },
    /// The rendering client's pages of `session_id`, after they changed.
    /// From any other client it changes nothing.
    ReportPreviewTabs {
        session_id: String,
        client_id: String,
        tabs: Vec<crate::PreviewTab>,
    },
    ReportPreviewInput {
        session_id: String,
        client_id: String,
    },
    ApplyPendingRelaunch,
    OpenLatestSession,
    /// Shut down every live provider and PTY, then acknowledge only after the
    /// FIFO store-write barrier has drained.
    ShutdownAllAndFlush,
    ReloadProvider,
    SetHostToken {
        host: String,
        token: Option<String>,
        /// The account email a host that takes one authenticates the token with; with no
        /// token, the one already saved with an email goes on with this one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        email: Option<String>,
    },
    /// Asks the host whose `token` is and saves it only when the host takes it, answering
    /// with [`CommandResponse::TokenCheck`].
    VerifyHostToken {
        host: String,
        token: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        email: Option<String>,
    },
    RefreshHostCredentials,
    LinkPullRequest {
        session_id: String,
        reference: String,
    },
    UnlinkPullRequest {
        session_id: String,
        key: tcode_core::pull_request::PullRequestKey,
    },
    WatchPullRequest {
        session_id: String,
        key: tcode_core::pull_request::PullRequestKey,
        watching: bool,
    },
    SetPullRequestWatchesPaused {
        session_id: String,
        paused: bool,
    },
    RefreshPullRequest {
        session_id: String,
        key: tcode_core::pull_request::PullRequestKey,
    },
    SetPullRequestFilesViewed {
        session_id: String,
        key: tcode_core::pull_request::PullRequestKey,
        paths: Vec<String>,
        viewed: bool,
    },
    /// A write to a linked pull request, answered with [`CommandResponse::PullRequestAction`].
    /// It is never retained for redelivery: a write resent after a lost answer could apply twice.
    RunPullRequestAction {
        session_id: String,
        key: tcode_core::pull_request::PullRequestKey,
        action: crate::PullRequestAction,
    },
    StopStackRebase {
        session_id: String,
        key: tcode_core::pull_request::PullRequestKey,
        stack: u64,
    },
    EditPullRequestReviewDraft {
        session_id: String,
        key: tcode_core::pull_request::PullRequestKey,
        edit: tcode_core::pull_request::PullRequestReviewDraftEdit,
    },
    SetProfileSecret {
        profile_id: String,
        name: String,
        value: Option<String>,
    },
    UpdateProfileSettings {
        profile_id: String,
        patch: ProfileSettingsPatch,
    },
    CreateThirdPartyProfile {
        provider: ProviderKind,
        name: String,
        base_url: String,
        model: Option<String>,
        api_key: String,
        inherit_config: bool,
    },
    /// Add a profile for another account of `provider`, in its own config
    /// directory, and start its sign-in. Answers with the new profile's id.
    /// `inherit_config` copies the user's settings, skills, commands and
    /// agents from the built-in profile's config directory, never its
    /// credentials.
    CreateAccountProfile {
        provider: ProviderKind,
        name: String,
        inherit_config: bool,
    },
    DeleteProfile {
        profile_id: String,
    },
    StartProviderLogin {
        profile_id: String,
    },
    SubmitProviderLoginCode {
        profile_id: String,
        code: String,
    },
    CancelProviderLogin {
        profile_id: String,
    },
    LogoutProvider {
        profile_id: String,
    },
    RefreshProviderStatus,
    /// Re-fetch account usage / rate-limit windows for every usage-capable
    /// provider profile (Codex, Claude Code).
    RefreshProviderUsage,
    CheckProviderVersions,
    /// Measure the host's [`crate::Topic::DiskUsage`] again, unless a
    /// measurement runs.
    MeasureDiskUsage,
    UpdateProviders {
        providers: Vec<ProviderKind>,
    },
    CancelProviderUpdate,
    SetSidebarCollapsed {
        collapsed: bool,
    },
    RunGitAction {
        session_id: String,
        action: GitAction,
        message: Option<String>,
        included: Option<Vec<String>>,
        feature_branch: Option<String>,
    },
    RefreshAcpRegistry,
    InstallAcpAgent {
        id: String,
    },
    CancelAcpInstall {
        id: String,
    },
    RemoveAcpAgent {
        id: String,
    },
    AddCustomAcpAgent {
        name: String,
        command: String,
        args: Vec<String>,
    },
    UpdateAcpAgent {
        id: String,
        patch: AcpAgentPatch,
    },
    SetActiveAcpAgent {
        session_id: String,
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    RefreshModels {
        provider: ProviderKind,
    },
    RefreshAcpCatalog {
        id: String,
    },
    RefreshProviderPlugins {
        profile_id: String,
        cwd: Option<PathBuf>,
    },
    InstallProviderPlugin {
        profile_id: String,
        entry_id: String,
        scope: PluginScope,
        cwd: Option<PathBuf>,
    },
    UninstallProviderPlugin {
        profile_id: String,
        entry_id: String,
        scope: PluginScope,
        cwd: Option<PathBuf>,
    },
    SetProviderPluginEnabled {
        profile_id: String,
        entry_id: String,
        scope: PluginScope,
        enabled: bool,
        cwd: Option<PathBuf>,
    },
    UpdateProviderPlugin {
        profile_id: String,
        entry_id: String,
        scope: PluginScope,
        cwd: Option<PathBuf>,
    },
    AddProviderMarketplace {
        profile_id: String,
        source: String,
        cwd: Option<PathBuf>,
    },
    RemoveProviderMarketplace {
        profile_id: String,
        name: String,
        cwd: Option<PathBuf>,
    },
    ResolvePluginChallenge {
        op_id: RuntimeOperationId,
        accept: bool,
    },
    CancelPluginOperation {
        profile_id: String,
    },
    StopPluginListing {
        profile_id: String,
    },
    ResetSettings,
    WriteRelaunchMarker {
        session_id: Option<String>,
        reopen_settings: String,
    },
    ClearRelaunchMarker,
    SetTerminalHeight {
        session_id: String,
        height: f32,
    },
    ToggleTerminalPanel {
        session_id: String,
    },
    CloseTerminalPanel {
        session_id: String,
    },
    RestartTerminal {
        session_id: String,
    },
    NewTerminal {
        session_id: String,
    },
    SplitTerminal {
        session_id: String,
        direction: TerminalSplitDirection,
    },
    ActivateTerminal {
        session_id: String,
        terminal_id: u64,
    },
    CloseTerminal {
        session_id: String,
        terminal_id: u64,
    },
    CaptureTerminalSelection {
        session_id: String,
        terminal_id: u64,
        selection: Option<TerminalSelection>,
    },
    RemoveTerminalContext {
        session_id: String,
        context_id: u64,
    },
    AddReviewComment {
        session_id: String,
        comment: ReviewComment,
    },
    RemoveReviewComment {
        session_id: String,
        index: usize,
    },
    CycleProjectSort,
    SetProjectIcon {
        project_id: String,
        png: Option<Vec<u8>>,
    },
    /// Register a project rooted at `root`. The host reads the path by its own
    /// rules — a leading `~` is its home and `..` folds — and validates it
    /// against its own filesystem; a client never decides whether a host path
    /// is absolute or exists. It answers `invalid_project_root` when the path is
    /// not an absolute, existing directory there.
    CreateProject {
        root: PathBuf,
    },
    CreateNewProject {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
    },
    /// Point a project at `root`, carrying every thread's working directory
    /// under the old root along. With `move_files` the host moves the old
    /// directory to `root` first, which must not exist yet; without it `root`
    /// must already be a directory there. A project already at `root` absorbs
    /// this one, threads included, and this one's id disappears. Refused with
    /// `project_busy` while a thread of the project has a turn in flight.
    SetProjectRoot {
        project_id: String,
        root: PathBuf,
        move_files: bool,
    },
    /// Start an import run. Progress, completion and the finalized index are
    /// host-owned: subscribe to [`crate::Topic::ExternalImport`] before sending
    /// this, and read the outcome from that replicated status. Returns
    /// [`CommandResponse::ExternalImportStarted(false)`] for an unknown
    /// project, and an `import_in_progress` error for a second concurrent run.
    StartExternalImport {
        project_id: String,
        threads: Vec<ExternalThread>,
    },
    ToggleProjectCollapsed {
        project_id: String,
    },
    PatchSettings {
        patch: SettingsPatch,
    },
    SettleChildren {
        session_id: String,
    },
    SettleSession {
        session_id: String,
    },
    SetFollowUp {
        session_id: String,
        on: bool,
        note: Option<String>,
    },
    SetParked {
        session_id: String,
        parked: bool,
    },
    DismissSettleSuggestion {
        session_id: String,
    },
    RevokeSelfSettle {
        session_id: String,
    },
    StopWatchingThreads {
        session_id: String,
        thread_ids: Vec<String>,
    },
    CancelAgent {
        session_id: String,
    },
    ControlRemoteChild {
        session_id: String,
        machine: String,
        thread_id: String,
        op: tcode_core::control::RemoteChildOp,
    },
    SetAutoSettle {
        session_id: String,
        enabled: bool,
    },
    UnsettleSession {
        session_id: String,
    },
    PinSession {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        order_key: Option<String>,
    },
    UnpinSession {
        session_id: String,
    },
    ReorderPinned {
        session_id: String,
        order_key: String,
    },
    ArchiveSession {
        session_id: String,
    },
    UnarchiveSession {
        session_id: String,
    },
    RenameSession {
        session_id: String,
        title: String,
    },
    RegenerateSessionTitle {
        session_id: String,
    },
    CancelTitleGeneration {
        session_id: String,
    },
    /// Fork the whole thread, or what came before the message `at` names.
    /// With `at`, holding everything through a finished turn.
    ForkThread {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<ForkAt>,
    },
    /// Move a thread into another project, continuing in `cwd` (the project root when
    /// absent; a relative path is taken from the root, and the directory must lie inside
    /// it). The next turn starts a fresh provider session there and hands it the
    /// conversation so far. Refused for archived threads, drafts, native subagent mirrors,
    /// threads with a dedicated worktree and busy threads.
    MoveSession {
        session_id: String,
        project_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<PathBuf>,
    },
    DeleteSession {
        session_id: String,
        remove_worktree: bool,
    },
    MergeWorktree {
        session_id: String,
    },
    DeleteProject {
        project_id: String,
    },
    MoveProject {
        project_id: String,
        machine: String,
        root: String,
        include_ignored: bool,
    },
    ResumeProjectMove {
        project_id: String,
    },
    /// Stop a project's move before it is committed on the other machine.
    /// With `force` the move ends here whatever the other machine did with
    /// it, which may then hold the project too.
    CancelProjectMove {
        project_id: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        force: bool,
    },
    MarkSessionUnread {
        session_id: String,
    },
    /// The client has loaded the thread's conversation and shown it as of
    /// the thread's `updated_at` value `through`. A subscription alone never
    /// marks a thread read: it may arrive long after the user gave up on a
    /// view that never loaded.
    MarkSessionRead {
        session_id: String,
        through: u64,
    },
    StartDraft {
        project_id: String,
        cwd: PathBuf,
    },
    StartScratchDraft,
    SetDraftWorkspace {
        session_id: String,
        mode: WorkspaceMode,
    },
    RestoreDraft {
        session_id: String,
    },
    /// What the composer of a thread never sent to holds. With text the host
    /// keeps the draft and lists it in the index; without, it is the
    /// project's new thread page again. A thread that was sent to ignores it.
    SetDraftText {
        session_id: String,
        text: String,
    },

    SendTurn {
        session_id: String,
        text: String,
        attachment_paths: Vec<PathBuf>,
    },
    /// Keep a user-authored turn in the session's in-memory queue until it is
    /// due. Scheduled turns deliberately share the ordinary queue and are not
    /// persisted as conversation events before delivery.
    ScheduleTurn {
        session_id: String,
        text: String,
        attachment_paths: Vec<PathBuf>,
        due: TurnDue,
    },
    ConfirmRelayAndSend {
        session_id: String,
        text: String,
        attachment_paths: Vec<PathBuf>,
    },
    Steer {
        session_id: String,
        text: String,
        attachment_paths: Vec<PathBuf>,
    },
    SteerQueued {
        session_id: String,
        id: u64,
    },
    DropQueued {
        session_id: String,
        id: u64,
    },
    /// Put queued message `id` just before `before`, or last when `None`.
    MoveQueued {
        session_id: String,
        id: u64,
        before: Option<u64>,
    },
    RetryTurn {
        session_id: String,
        turn_id: String,
    },
    Interrupt {
        session_id: String,
    },
    ForceTerminate {
        session_id: String,
    },
    /// Stop one piece of the thread's background work, or all of it with no
    /// `task_id`; only offered where the provider's `Caps::background` stops it.
    StopBackgroundTask {
        session_id: String,
        task_id: Option<String>,
    },
    /// Move the thread's running call `item_id` into the background; only
    /// offered where the provider's `Caps::background` can.
    MoveToBackground {
        session_id: String,
        item_id: String,
    },
    /// Ask the provider to compact the session's context now; only offered
    /// where the provider has a native operation (`Caps::manual_compaction`).
    CompactContext {
        session_id: String,
    },
    /// Set, replace, pause or resume the harness's standing goal; only offered
    /// where the provider has one (`Caps::goals`). `None` keeps the value.
    SetGoal {
        session_id: String,
        objective: Option<String>,
        status: Option<agent::GoalStatus>,
    },
    ClearGoal {
        session_id: String,
    },
    RespondApproval {
        session_id: String,
        request_id: String,
        decision: ApprovalDecision,
    },
    RespondUserInput {
        session_id: String,
        request_id: String,
        answers: serde_json::Map<String, serde_json::Value>,
    },
    SetActiveModel {
        session_id: String,
        provider: ProviderKind,
        model: Option<String>,
        profile_id: Option<String>,
    },
    SetActiveCollaboration {
        session_id: String,
        collaboration_id: String,
    },
    ResearchModel {
        model: tcode_core::collaboration::ModelRef,
        lead: tcode_core::collaboration::ModelRef,
    },
    RefreshCollaborationTemplates,
    SetActiveOption {
        session_id: String,
        id: String,
        value: Option<serde_json::Value>,
    },
    LoadBranches {
        session_id: String,
    },
    CheckoutBranch {
        session_id: String,
        branch: String,
    },
    ToggleFavoriteModel {
        provider: ProviderKind,
        profile_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        acp_agent_id: Option<String>,
        model: String,
    },
    /// Rewind the thread to before the prompt that opened absolute turn
    /// `turn`, or before the steer `steer` in it, through its harness.
    RewindTurn {
        session_id: String,
        turn: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        steer: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checkpoint_id: Option<String>,
        mode: RewindMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_id: Option<String>,
    },
    /// What [`Self::RewindTurn`] would restore, where the harness can tell
    /// before restoring anything; answered with
    /// [`CommandResponse::RewindPreview`].
    PreviewRewind {
        session_id: String,
        turn: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        steer: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checkpoint_id: Option<String>,
        mode: RewindMode,
    },
    /// Undo the thread's latest rewind while its harness keeps it undoable
    /// (until the next message), or return to the branch it left.
    UndoRewind {
        session_id: String,
        checkpoint_id: String,
    },
    OpenRewoundBranch {
        session_id: String,
        turn: usize,
        checkpoint_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkAt {
    pub turn: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum CommandResponse {
    Unit,
    PullRequestLinked {
        key: tcode_core::pull_request::PullRequestKey,
        already_linked: bool,
    },
    PullRequestAction(crate::PullRequestActionResult),
    ProjectId(Option<String>),
    SessionId(Option<String>),
    ProfileId(String),
    PendingRelaunchSection {
        section: Option<String>,
        session_id: Option<String>,
    },
    ExternalImportStarted(bool),
    ChildrenSettled(SettleChildrenResult),
    /// `VerifyHostToken`: what the host answered; the token was saved only when accepted.
    TokenCheck(tcode_core::settings::TokenCheck),
    RewindPreview(agent::RewindPreviewResult),
    /// `Interrupt` before the next turn reached the provider: the messages
    /// that were waiting for it, taken out of the queue for the composer.
    Unsent(Vec<UnsentMessage>),
}

/// A message the user sent that Stop took back before the provider had it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsentMessage {
    pub text: String,
    pub attachments: Vec<agent::Attachment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChildSettlement {
    pub thread_id: String,
    pub delivery: tcode_core::settlement::AgentDelivery,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettleChildrenResult {
    pub settled: Vec<ChildSettlement>,
    pub skipped: Vec<ChildSettlement>,
}

impl Command {
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Self::LinkPullRequest { session_id, .. }
            | Self::UnlinkPullRequest { session_id, .. }
            | Self::WatchPullRequest { session_id, .. }
            | Self::SetPullRequestWatchesPaused { session_id, .. }
            | Self::SetPullRequestFilesViewed { session_id, .. }
            | Self::RefreshPullRequest { session_id, .. }
            | Self::RunPullRequestAction { session_id, .. }
            | Self::StopStackRebase { session_id, .. }
            | Self::EditPullRequestReviewDraft { session_id, .. }
            | Self::RunGitAction { session_id, .. }
            | Self::SetActiveAcpAgent { session_id, .. }
            | Self::SetTerminalHeight { session_id, .. }
            | Self::ToggleTerminalPanel { session_id, .. }
            | Self::CloseTerminalPanel { session_id, .. }
            | Self::RestartTerminal { session_id, .. }
            | Self::NewTerminal { session_id, .. }
            | Self::SplitTerminal { session_id, .. }
            | Self::ActivateTerminal { session_id, .. }
            | Self::CloseTerminal { session_id, .. }
            | Self::CaptureTerminalSelection { session_id, .. }
            | Self::RemoveTerminalContext { session_id, .. }
            | Self::AddReviewComment { session_id, .. }
            | Self::RemoveReviewComment { session_id, .. }
            | Self::SettleChildren { session_id }
            | Self::SettleSession { session_id, .. }
            | Self::SetFollowUp { session_id, .. }
            | Self::SetParked { session_id, .. }
            | Self::DismissSettleSuggestion { session_id }
            | Self::RevokeSelfSettle { session_id }
            | Self::StopWatchingThreads { session_id, .. }
            | Self::CancelAgent { session_id }
            | Self::ControlRemoteChild { session_id, .. }
            | Self::UnsettleSession { session_id, .. }
            | Self::PinSession { session_id, .. }
            | Self::UnpinSession { session_id }
            | Self::ReorderPinned { session_id, .. }
            | Self::SetAutoSettle { session_id, .. }
            | Self::ArchiveSession { session_id, .. }
            | Self::MoveSession { session_id, .. }
            | Self::UnarchiveSession { session_id, .. }
            | Self::RenameSession { session_id, .. }
            | Self::RegenerateSessionTitle { session_id }
            | Self::CancelTitleGeneration { session_id }
            | Self::DeleteSession { session_id, .. }
            | Self::MergeWorktree { session_id, .. }
            | Self::MarkSessionUnread { session_id, .. }
            | Self::MarkSessionRead { session_id, .. }
            | Self::SetDraftWorkspace { session_id, .. }
            | Self::SetDraftText { session_id, .. }
            | Self::SendTurn { session_id, .. }
            | Self::ScheduleTurn { session_id, .. }
            | Self::ConfirmRelayAndSend { session_id, .. }
            | Self::Steer { session_id, .. }
            | Self::SteerQueued { session_id, .. }
            | Self::DropQueued { session_id, .. }
            | Self::MoveQueued { session_id, .. }
            | Self::RetryTurn { session_id, .. }
            | Self::Interrupt { session_id, .. }
            | Self::StopBackgroundTask { session_id, .. }
            | Self::MoveToBackground { session_id, .. }
            | Self::ForceTerminate { session_id }
            | Self::CompactContext { session_id, .. }
            | Self::SetGoal { session_id, .. }
            | Self::ClearGoal { session_id, .. }
            | Self::RespondApproval { session_id, .. }
            | Self::RespondUserInput { session_id, .. }
            | Self::SetActiveModel { session_id, .. }
            | Self::SetActiveCollaboration { session_id, .. }
            | Self::SetActiveOption { session_id, .. }
            | Self::LoadBranches { session_id, .. }
            | Self::CheckoutBranch { session_id, .. }
            | Self::RewindTurn { session_id, .. }
            | Self::PreviewRewind { session_id, .. }
            | Self::UndoRewind { session_id, .. }
            | Self::OpenRewoundBranch { session_id, .. } => Some(session_id),
            Self::ForkThread { id, .. } => Some(id),
            _ => None,
        }
    }

    /// Secret-bearing payloads may be retained in memory, never on disk.
    pub fn contains_secret(&self) -> bool {
        matches!(
            self,
            Self::SetHostToken { .. }
                | Self::VerifyHostToken { .. }
                | Self::SetProfileSecret { .. }
                | Self::CreateThirdPartyProfile { .. }
                | Self::SubmitProviderLoginCode { .. }
        )
    }

    /// Idempotent controls and reads do not need retained delivery, and a
    /// pull request action must not have it. All other variants are retained
    /// writes, including settings assignments: repeating an old assignment
    /// after a newer one would undo user intent.
    ///
    /// Terminal input (keys, pastes, mouse and focus reports) and the drawer
    /// height are a live stream, not retained: bytes typed for whatever the
    /// terminal showed then are wrong to replay into it after a relaunch, and
    /// a burst of them would evict pending messages from the bounded outbox.
    /// A preview report is not retained either: losing the link releases
    /// rendering, so the host would refuse it when replayed.
    pub fn requires_delivery_key(&self) -> bool {
        !matches!(
            self,
            Self::TerminalInput { .. }
                | Self::SetTerminalHeight { .. }
                | Self::ResizeTerminal { .. }
                | Self::PreviewReply { .. }
                | Self::ReportPreviewTabs { .. }
                | Self::ReportPreviewInput { .. }
                | Self::ShutdownAllAndFlush
                | Self::OpenLatestSession
                | Self::RefreshHostCredentials
                | Self::RunPullRequestAction { .. }
                | Self::PreviewRewind { .. }
                | Self::RefreshProviderStatus
                | Self::RefreshProviderUsage
                | Self::CheckProviderVersions
                | Self::MeasureDiskUsage
                | Self::RefreshAcpRegistry
                | Self::RefreshModels { .. }
                | Self::RefreshAcpCatalog { .. }
                | Self::RefreshProviderPlugins { .. }
                | Self::LoadBranches { .. }
        )
    }
}

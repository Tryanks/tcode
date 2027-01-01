#![recursion_limit = "1024"]

mod command;
mod event;
mod index;
pub use index::index_fingerprint;
mod machine;
pub use machine::{
    EndedProjectMove, MachineCaller, MachineRequest, MachineRequestKind, MachineResponse,
    MoveBlocker, MoveOutcome, MovePart, MovePause, MovePhase, MoveState, ProjectMovePreview,
    ProjectMoveStatus, ProjectMovesState,
};
mod original;
pub use original::{OriginalMetadata, OriginalReply, OriginalRequest, OriginalTarget};
mod preview;
mod pull_request;
mod query;
pub use preview::{
    DevServer, PreviewClient, PreviewPart, PreviewRequest, PreviewResponse, PreviewSession,
    PreviewTab,
};
pub use pull_request::{
    MAX_PULL_REQUEST_MEDIA_BYTES, PullRequestAction, PullRequestActionResult,
    PullRequestActionState, PullRequestActor, PullRequestCapabilities, PullRequestComment,
    PullRequestConversation, PullRequestFile, PullRequestFileText, PullRequestFiles,
    PullRequestLabel, PullRequestLabelCandidate, PullRequestLabelCandidates, PullRequestMedia,
    PullRequestMergeState, PullRequestPatch, PullRequestPermissions, PullRequestReaction,
    PullRequestReactionContent, PullRequestRead, PullRequestReadResponse, PullRequestRejection,
    PullRequestReviewAnchor, PullRequestReviewState, PullRequestReviewThread,
    PullRequestReviewVerdict, PullRequestReviewer, PullRequestReviewerCandidate,
    PullRequestReviewerCandidates, PullRequestReviewerKind, PullRequestReviewerState,
    PullRequestStackActionState, PullRequestStackHead, PullRequestStackLayerState,
    PullRequestStackPushAccess, PullRequestThreadReplies, PullRequestViewedFiles,
    PullRequestViewedState, max_pull_request_media_bytes,
};
pub mod terminal;
mod usage;
pub use usage::{
    AccountUsage, ModelUsage, ProjectUsage, UsagePricing, UsageReport, UsageScan, UsageSource,
    UsageSourceStatus, UsageTotals, UsageUnavailable,
};
mod wire;

pub use command::{
    ChildSettlement, Command, CommandResponse, ForkAt, SettingsPatch, SettleChildrenResult,
    TerminalSelection, ThreadExportFormat, TurnDue, UnsentMessage,
};
pub use event::{
    AccountDiskUsage, AcpMarketplaceItem, AgentStatus, ArchivedSessions, AskingKind,
    BackgroundActivity, BackgroundTaskStatus, ChildRequests, ControlActivityEntry, ControlStatus,
    DictationUpdate, DiskUsage, DiskUsagePart, DiskUsageState, DualSeat, DualStatus,
    EndpointDescription, EndpointPresetDescription, EventEnvelope, ExternalImportState,
    ExternalImportStatus, ForkAvailability, ForkStatus, GitActionRequest, GitStatusStatus,
    HarnessDescription, HarnessPermission, ImportFailure, IndexSnapshot, IndexSummary,
    InjectedChannel, InjectedInstructions, InjectedServer, InjectedTools, LeftOrphan,
    MergeWorktreeFailure, NativeSubagentStatus, NoticeSeverity, PendingRewind, PluginCatalogState,
    PluginChallenge, PluginChallengeKind, PluginOperationTarget, PluginStaleReason,
    PluginsDescription, ProjectClone, ProjectCloneState, ProviderDiskUsage, ProviderPluginCatalog,
    ProviderUpdateAvailable, ProviderUpdateRun, ProviderVersionStatus, ProvidersStatus,
    QueuedMessageStatus, QueuedPending, RewindBlocked, RewindStatus, RuntimeEffect, RuntimeError,
    RuntimeNotice, RuntimeNotification, RuntimeOperationId, RuntimeToast, Scope,
    ScopedProviderChoice, ServerEvent, SessionActivity, SessionPage, SessionPlan, SessionStatus,
    SettledCursor, SettledScope, SpeechModelState, SpeechModelStatus, StorageMigration,
    SubagentAsking, TcodeDiskUsage, TcodePluginStatus, TcodeUpdateStatus, TerminalContextStatus,
    TerminalSplitStatus, TerminalStatus, ThreadWakes, Topic, WorkflowRunStatus,
};
pub use query::{
    AgentAccess, AgentGrant, AgentScope, ControlActivityFilter, ControlActivityPage,
    ControlActivityThread, DeviceAccess, DirectoryListing, ExternalHistory, ExternalThread,
    GitDiffResult, GitDiffScope, GitFileText, GroupAccess, GroupAction, GroupChoice,
    GroupDeviceAccess, GroupDeviceInfo, GroupInfo, GroupInvitation, GroupMachineInfo, Hidden,
    HostedDevice, HostingAction, HostingState, IconImageEntry, Inbound, MAX_STORED_OUTPUT_COLS,
    MAX_THREAD_EXPORT_BYTES, MachineRoles, MessageMark, ModelGrant, OUTPUT_PREVIEW_BYTES,
    OwnInterfaces, PathEntry, PathInfo, PathKind, PluginMarketplaceCount, PluginOffer,
    PluginOfferAccount, PluginPage, Query, QueryResponse, RecentDir, SESSION_HISTORY_RECORDS,
    SESSION_WINDOW_BYTES, STORED_OUTPUT_ROWS, SessionContentHits, SessionSearchHit, SourceTool,
    SpaceAction, SpaceApproval, SpaceInfo, SpacePolicy, TerminalShells, TraverseLookupState,
    TraverseLookupStatus, TraverseManifestState, TraverseManifestStatus, TraverseRelayStatus,
    TraverseSourceStatus, WorkspaceListing,
};
pub use terminal::{TerminalDelta, TerminalFrame};
pub use wire::{
    ClientMessage, ClientPayload, HostMessage, MAX_LINE_BYTES, Principal, ProtocolError,
    Subscription, decode_client_line, decode_host_line, encode_line, read_host_line,
};

mod version;
pub use version::{
    AppVersion, BuildVersion, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION, UpdateMode, UpdateProgress,
    UpdateReply, UpdateRequest, UpdateWay, app_version, is_newer,
};

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests;

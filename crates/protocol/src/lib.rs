//! Serializable contract between tcode clients and hosts.
//!
//! Data-carrying enums deliberately use explicit `type`/`content` tagging.
//! Unknown data-carrying variants are decode errors; callers should use the
//! wire helpers, which turn those errors into [`ProtocolError`] values.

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
    DevServer, PreviewClient, PreviewRequest, PreviewResponse, PreviewSession, PreviewTab,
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
mod wire;

pub use command::{
    ChildSettlement, Command, CommandResponse, ForkAt, SettingsPatch, SettleChildrenResult,
    TerminalSelection, ThreadExportFormat, TurnDue, UnsentMessage,
};
pub use event::{
    AccountDiskUsage, AcpMarketplaceItem, AgentStatus, ArchivedSessions, AskingKind,
    BackgroundActivity, BackgroundTaskStatus, ChildRequests, ControlActivityEntry, ControlStatus,
    DiskUsage, DiskUsagePart, DiskUsageState, EndpointDescription, EndpointPresetDescription,
    EventEnvelope, ExternalImportState, ExternalImportStatus, ForkAvailability, ForkStatus,
    GitActionRequest, GitStatusStatus, HarnessDescription, HarnessPermission, ImportFailure,
    IndexSnapshot, IndexSummary, InjectedChannel, InjectedInstructions, InjectedServer,
    InjectedTools, LeftOrphan, MergeWorktreeFailure, NativeSubagentStatus, NoticeSeverity,
    PendingRewind, PluginCatalogState, PluginChallenge, PluginChallengeKind, PluginOperationTarget,
    PluginStaleReason, PluginsDescription, ProviderDiskUsage, ProviderPluginCatalog,
    ProviderUpdateAvailable, ProviderUpdateRun, ProviderVersionStatus, ProvidersStatus,
    QueuedMessageStatus, RewindBlocked, RewindStatus, RuntimeEffect, RuntimeError, RuntimeNotice,
    RuntimeNotification, RuntimeOperationId, RuntimeToast, Scope, ScopedProviderChoice,
    ServerEvent, SessionActivity, SessionPage, SessionPlan, SessionStatus, SettledCursor,
    SettledScope, StorageMigration, SubagentAsking, TcodeDiskUsage, TcodeUpdateStatus,
    TerminalContextStatus, TerminalSplitStatus, TerminalStatus, ThreadWakes, Topic,
};
pub use query::{
    AgentAccess, AgentGrant, AgentScope, ControlActivityFilter, ControlActivityPage,
    ControlActivityThread, DeviceAccess, DirectoryListing, ExternalHistory, ExternalThread,
    GitDiffResult, GitDiffScope, GitFileText, GroupAction, GroupDeviceAccess, GroupInfo,
    GroupMachineInfo, HostedDevice, HostingAction, HostingState, IconImageEntry,
    MAX_STORED_OUTPUT_COLS, MAX_THREAD_EXPORT_BYTES, ModelGrant, OUTPUT_PREVIEW_BYTES, PathEntry,
    PathInfo, PathKind, Query, QueryResponse, RecentDir, SESSION_HISTORY_RECORDS,
    SESSION_WINDOW_BYTES, STORED_OUTPUT_ROWS, SessionContentHits, SessionSearchHit, SourceTool,
    SpaceAction, SpaceApproval, SpaceInfo, SpacePolicy, TraverseLookupState, TraverseLookupStatus,
    TraverseManifestState, TraverseManifestStatus, TraverseRelayStatus, TraverseSourceStatus,
    WorkspaceListing,
};
pub use terminal::{TerminalDelta, TerminalFrame};
pub use wire::{
    ClientMessage, ClientPayload, HostMessage, MAX_LINE_BYTES, Principal, ProtocolError,
    Subscription, decode_client_line, decode_host_line, encode_line,
};

// The number changes once per release whose wire differs from the previous
// release's, when the release is cut (CONTRIBUTING.md, principle 9). A wire
// change between releases keeps the number and adds a note under "unreleased";
// cutting the release bumps the number once and folds the notes into its line.
//
// Version 4 adds client-generated command deduplication keys; version 5 moves
// authentication into the transport, so hello carries no token; version 6
// sends index and history changes instead of whole replacements and
// compresses the native transport; version 7 carries the running turn and
// the requests it waits on in the session status; version 8 (v0.2.0) adds
// the Cursor and Grok provider kinds, which an older peer cannot decode
// because `ProviderKind` has no unknown fallback, sends Orchestrate rows that
// leave bundled guidance out, adds provider plugin catalogs with their
// commands, challenges and switches, merges provider update availability per
// check round with UpdateProviders replacing UpdateProvider and a sequential
// update run status, replaces marking a thread read when subscribed with the
// client's MarkSessionRead, moves working/turn_running into host-authored
// session activity with action availability, full usage and meter capacity, a
// separate session plan topic, shared worktree facts and archived-list
// revisions, makes session log cursors stored row positions, and acknowledges
// a subscription to an unloaded thread after its window; version 9 (v0.2.1)
// removes the app Plan commands, interaction mode, proposed-plan snapshots,
// SelectUltrathink and ultrathink_armed, so an older peer sending a removed
// command is rejected, replaces approval modes with native permission options
// and requested selections, makes Orchestrate child approval Auto the default,
// and adds Shared Spaces: transport principals with a policy revision, the
// scope and space-index topics with correlated scope snapshots, space hosting
// actions including atomic member removal with link rotation and the created
// space id, device access, optional stored-event authors, and a space id on
// pairing with the space name in the paired reply and two pairing rejections;
// version 10 (v0.2.2) adds ImageRead, ToolCall.image_reads metadata and
// ReadItemImage for fetching model-read image bytes outside timeline windows;
// version 11 (v0.2.3) replaces SessionActivity.background_only with waiting, which
// also covers unfinished child threads and a finished child awaiting settle,
// carries a dispatched child's execution, delivery and latest run in
// SessionActivity.agent and adds SessionActivity.failed; adds the
// CreateNewProject, StartScratchDraft, SetProjectRoot (with the
// WorkingDirectoryMissing runtime error), CancelAgent, PinSession,
// UnpinSession, ReorderPinned and ReorderActive commands and thread metadata's
// pinned_at, pin_order, active_order and cancelled_at; gives thread metadata
// Settled/Active overrides and lifecycle timestamps, with UnsettleSession
// replacing MakeSessionActive, SetAutoSettle and global and per-project
// settlement settings, and removes idle AutoArchiveSweep/ArchivedCount, the
// idle-auto-archive settings, Settings.collapsed_threads, SetThreadCollapsed
// and orchestrate archive_on_complete; stored messages carry a
// human/agent/server origin; the Preview topic no longer names a session;
// Settings.traverse and SettingsPatch::Traverse carry a list of sources,
// official or self-hosted, and HostingState.traverse reports each source's
// manifest, relays with latency and home relay, and pkarr lookup checks; adds
// pull requests: linked PRs in SessionMeta with LinkPullRequest,
// UnlinkPullRequest and the PullRequestLinked result, WatchPullRequest with
// the PullRequestWatch toast and SessionStatus.pull_request_tools,
// Query::PullRequest reading files (paged by an opaque cursor in
// PullRequestFiles.next_cursor), file text, conversation, review thread
// replies, viewed files, media, label and reviewer candidates (by opaque id),
// ActionState and StackState, SetPullRequestFilesViewed, RefreshPullRequest,
// RunPullRequestAction for comments, reviews, replies and resolutions,
// reactions (typed names), edits, labels, reviewers, ready/draft, close,
// reopen, revert, branch update, merge, auto-merge, MergeStack and RebaseStack
// with their typed results (UpToDate, Queued, AutoMergeEnabled, Opened,
// Pending, MergeUnconfirmed, RebaseStarted, Rebased, RebaseStopped) and the
// StackUnknown and Unsupported rejections, EditPullRequestReviewDraft with
// pull_request_reviews and pull_request_operations on thread metadata, the
// PullRequestStack toast, settings project_merge_methods and
// remove_agent_credits_on_merge with their patches, snapshots whose
// additions, deletions and changed_files may be null, and host capabilities
// (update_merge, host_viewed_marks, merge_message, labels) on the
// conversation and action state; Settings.github becomes
// Settings.source_control, whose hosts carry a kind (github, forgejo, gitea,
// gitlab, bitbucket, azure) and a per-host status with kind, added, credential
// source (saved_basic with its email, saved_bearer), resolution order, problem
// (which may be unverified), token_url, access_token_url and token_scopes,
// patched by SourceControlHost and RemoveSourceControlHost, with SetHostToken
// (optional email) and RefreshHostCredentials replacing SetGitHubToken and
// RefreshGitHubCredentials.
//
// Version 12 (v0.2.4) gives thread metadata branch_pull_request, the pull
// request discovery found on the thread's checkout branch, shown without a
// link; the pull request source created becomes opened, and links stored as
// created, which branch discovery made, are dropped as metadata is read;
// pull request mergeability adds pending, a host still working it out, beside
// unknown; the PullRequestWatch toast's notice gains merged; and
// SessionStatus.pull_request_tools carries attached and replaces the
// instructions string with a list of verbatim texts, each with the channel
// that carries it (the linking instructions through the provider's
// instruction channel, an MCP server's instructions, Codex's developer
// instructions).
//
// Version 13 (v0.2.5) gives SessionMeta pull_request_watches_paused for
// retained watch subscriptions; ReadFileBytes accepts an optional max_bytes
// read budget, capped by the host attachment policy; ReadItemImagePreview
// returns optional previews of recorded tool images; ReadImagePreview returns
// optional size-specific static attachment previews; ReadItemImage accepts
// the same optional network read budget; TurnRetry events,
// SessionStatus.turn_retry and the RetryTurn command support native capacity
// continuations; the agent event stream gains steer_rejected, a provider's
// report that the correlated steer reached it after its turn had ended, after
// which the host sends the text as an ordinary turn; index subscriptions may
// carry known_index, with matching content receiving IndexUnchanged instead
// of a snapshot; ReadFilePreview rejects files larger than 512 KiB before
// transferring bytes; SessionUsageChanged carries usage and meter capacity
// when the rest of the session status is unchanged, while subscription replies
// remain full statuses; IndexActivitiesChanged sends changed activity entries
// when other index facts are unchanged, while subscription replies remain full
// index snapshots; explicit original reads use a raw-byte iroh bi-stream or
// the authenticated browser /original endpoint, with bounded
// ReadFileBytes/ReadItemImage control queries unchanged; Project.quick_chat
// identifies host-owned quick chats in replicated metadata; and the protocol
// adds SettleChildren and its ChildrenSettled command response.
//
// Version 14 (v0.2.6) adds the CommandOutput topic and its
// CommandOutputReplaced event, pushed while a command's output grows, which
// replace the RenderStoredOutput query and the TerminalFrame query response.
//
// Version 15 (v0.2.7): AgentStatus gains `report`, what a dispatched child
// owes its lead (none, expected, reported, unreported, failed), and
// SessionMeta carries the child's `expectation`; the protocol adds the
// CompactContext command, which asks a provider with a native compaction
// operation to compact now.
//
// Version 16 (v0.3.0-rc.1) adds machine groups: HostingAction gains Group
// with GroupAction (create, join, leave, regenerate and pause the group link,
// remove a machine, admit a declined device); HostingState carries the group
// with its link, machines and declined devices; HostedDevice marks group
// members; and RevokeDevice removes a group member from every machine of the
// group.
//
// Version 17 (v0.3.0-rc.2): a machine in a group pairs devices and machines
// with its one-time invitation alone, so GroupAction loses RegenerateLink and
// SetLinkEnabled, Create and Join lose their device lists (every full-access
// device is brought), GroupInfo loses its link fields and HostedDevice its
// group mark.
//
// Version 18 (v0.3.0-rc.3): ReadImagePreview's crop_to_square becomes cover,
// and image previews keep the source's shape instead of being cropped to the
// tile.
//
// Version 19 (v0.3.0): an original's metadata, the OriginalReady reply and
// the browser /original response (X-Image-Dimensions) carry the image's
// displayed size; the provider_relay event and timeline entry carry `prompt`,
// the handoff as sent to the new provider; the agent event stream gains
// goal_updated, SessionStatus carries the harness's standing goal, and the
// protocol adds the SetGoal and ClearGoal commands. tcode_control (#929):
// SessionMeta carries control_grant, control_grant_requests, references,
// follow_up, parked_at, settle_suggestion_dismissed_at, self_settle,
// started_by and control_watches; Settings carries control and
// settlement_automation with the ControlEnabled, ControlDefaultGrant,
// ControlProjectGrant and SettlementAutomation patches; the agent event stream
// gains control_action; the protocol adds the SetControlGrant,
// RespondControlGrant, AddThreadReference, RemoveThreadReference, SetFollowUp,
// SetParked, DismissSettleSuggestion and RevokeSelfSettle commands and the
// ControlActivity and ReviewRecords queries; SessionStatus.pull_request_tools
// (InjectedPullRequestTools) becomes injected_tools (InjectedTools), listing
// every offered server's tools with the servers that offer them
// (InjectedServer), and SessionStatus gains control; RuntimeNotice gains
// review_recorded and reference_boundary_crossed; AddThreadReference answers
// ThreadReferenceAdded. Thread moves: the protocol adds the MoveSession
// command, SessionMeta carries moved_from, and the provider_relay event and
// timeline entry carry moved_from, the directory a moved thread's handoff
// left.
//
// Version 20 (v0.3.1): the protocol adds the SetPullRequestWatchesPaused
// command, and Interrupt no longer pauses a thread's watches between turns.
//
// Version 21 (v0.3.2): SessionMeta drops branch_pull_request; a thread shows
// only the pull requests linked to it. ApprovalRequest carries parent_item_id,
// the subagent that asked, and SessionStatus carries pending approvals and
// input while the provider is live, not only during a turn.
//
// Version 22 (v0.3.3): the protocol adds the MoveQueued command and the
// ThreadAnchorTurn query.
//
// Version 23 (v0.3.4): the assistant_message item carries `summarized`, set
// when the provider delivered a summary of the message rather than its text.
//
// Version 24 (v0.4.0-rc.1): provider sign-in commands (StartProviderLogin,
// SubmitProviderLoginCode, CancelProviderLogin, LogoutProvider) with a
// provider snapshot's `login`, the ProfileId response to
// CreateAccountProfile, CreateThirdPartyProfile's `inherit_config`, the
// ProfileConfig runtime error and the SharedCredentials probe diagnostic;
// the plan item kind with plan approvals, decision and timeline feedback,
// and no per_prompt_system instruction channel; a command output frame's
// scrolled-off history and lines_evicted; one snapshot answering an events
// subscription to the end of the log; canonical tool_call items from every
// provider (output, image_reads, Codex sleep and image_generation, Grok's
// server/tool names) stored with item_version 1; a session plan's
// explanation; and the item_backgrounded event.
//
// Version 25 (v0.4.0-rc.2): SessionMeta drops orchestrate_enabled and
// result_max_chars and carries session_transfer_from; subagents start
// through tcode_control; SessionActivity's latest_activity; favorite_models
// rows {provider, profile_id, model} and ToggleFavoriteModel's provider and
// profile_id; TerminalDelta's scrolled and the CommandOutputDelta push; the
// Hosting topic with HostingReplaced instead of polling Query::Hosting;
// TerminalInput and SetTerminalHeight without a delivery key; the
// ProviderUsageChanged event; Settings' scroll_to_latest_on_send with the
// ScrollToLatestOnSend patch; and the provider_batch_line_break runtime
// error.
//
// Version 26 (v0.4.0-rc.3): the PreviewSession topic (PreviewSessionReplaced)
// and the Preview topic's PreviewClient with PreviewRenderingReplaced; the
// ShowPreviewHere, ReportPreviewTabs and ReportPreviewInput commands;
// PreviewRequest's selector and ref targets, the outline snapshot, a status
// reply's generation and console, and Screenshot's ref and full_page; the
// DevServers, StorageMigration and DiskUsage topics with MeasureDiskUsage;
// the settings_unreadable runtime error; Settings without
// auto_open_task_panel, the model-fallback stop and its review settings (with
// ModelFallbackBlocked, FallbackReviewReady and their patches), without
// orchestrate's decision and child models (and OrchestrateTurn), and without
// computer_use's allow_foreground_fallback and plugins with their patches;
// source-control status's login and rejected problem with VerifyHostToken
// and TokenCheck; per-profile plugin catalogs told apart by context_cwd with
// latest_version, always_on and other_project; ProvidersStatus' harnesses and
// the per-field ProfileSettingsPatch, shared_env, ACP agent EnvVar rows,
// AwaitingDevice and MissingApiKey; rewind following each harness
// (RewindTurn's steer, checkpoint_id and client_id, PreviewRewind,
// UndoRewind, RewindPrefill, RewindStatus and the rewind agent events); the
// BeginUpload, WriteUpload and DiscardUpload queries; ProviderStart and
// ProviderClosed's harness; ForkThread's at (ForkAt), ForkStatus and
// SessionMeta's fork_origin and ForkPoint pending_fork; ControlActivity's
// filter and page; HarnessDescription's native_mcp_config and permission,
// NativeMcpServers and SetDefaultPermission; RewindUndoClosed,
// SettingsKept and SettingsApplied; background work (BackgroundTaskList,
// StopBackgroundTask, ForceTerminate, stopping_since, MoveToBackground,
// SessionActivity's background, unsettled and wakes instead of waiting,
// BackgroundTaskStatus and AgentExecution::Background); ChildExpectation's
// undelivered; and BrowseDirectories (DirectoryListing), Settings'
// new_project_dir, project_start and project_start_custom with their
// patches, and CreateNewProject's parent.
//
// Version 27 (v0.4.0): the session_moved agent event (with parent_item_id)
// and timeline entry; ApprovalRequest's reason and blocked_path, and the
// exec_command kind's description; the worktree_requested and
// worktree_resolved agent events, the worktree timeline entry and
// SessionMeta's other_worktrees; spaces' SpacePolicy, carried by SpaceInfo,
// the Space principal and scope and set by SpaceAction set_policy; and the
// {"type":"ssh"} stream carrying an SSH connection to the machine.
//
// Version 28 (v0.4.1): a field may be missing only where the sender leaves
// it out at its empty value, and nothing stands in for any other (a
// principal, scope or space without a policy no longer reads as
// unrestricted); unreadable rows, records too large for a line
// (record_withheld with row, OriginalTarget's record) and what a host could
// not read (HostProblem's credentials_unreadable and cli_failed,
// RuntimeError's file_unreadable, mcp_unavailable,
// title_attachment_unreadable, orphan_sweep_skipped and orphans_left,
// ProvidersStatus' secrets_unreadable, model_errors, model_problems and
// login_shell_unread, the version lookups' errors, TokenCheck's unreadable,
// GitStatusStatus' error, the unreadable lists of ExternalHistory,
// SessionContentHits and WorkspaceListing, ImportFailure) are sent rather
// than dropped; the agent event stream gains unreadable_record,
// session_model and command_execution's input, and loses plan_resolved,
// proposed_plan_delta, proposed_plan, model_fallback_detected, turn_blocked
// and approval_resolved's approve, approve_for_session and deny; the
// tool_call item's family, the file_change item's output, and no
// user_message context_len; OptionRole's effort, context_window, speed and
// thinking, SelectOption's speed, summary and approval, OptionDescriptor's
// minimum, and harness-reported option selections (provider_option_unconfirmed,
// running_model, model_unconfirmed); SessionStatus' preparing_turn,
// goal_control, manual_compaction, background_control and
// harness_option_labels; cancel and stop commands for plugin operations and
// listings, ACP installs, title generation, stack rebases and provider
// updates; Interrupt's unsent; host-clock times (ScheduleTurn's TurnDue,
// ScopeSnapshot's host_unix_ms, PullRequest's fresh_for, SetFollowUp's on
// and note); pull request files' url and optional counts, PullRequestKeys
// in ThreadWakes, PullRequestStack without url, optional updated_at; and
// SourceTool's claude_agent_sdk, GitDiffResult's base, SessionActivity's
// settle_blocked, ProviderSnapshot's supported_from, ExternalThread's
// profile_id, HarnessDescription's PluginsDescription and home_path,
// preview_request_cancelled, the shorten_long_commands and
// background_commands_on_steer settings, and no unknown GitDiffScope or
// SourceTool, HostingAction new_code, WorktreeSeeded limit_reached,
// RewindStatus running_turn or full group rejection.
//
// Version 29 (v0.4.2): PreviewClient's on_host.
//
// Version 30 (v0.4.4): the provider_relay event and timeline entry carry left
// (LeftSession), the native session the handoff left with the profile and
// options the thread had there, the agent event stream gains relay_undone,
// and ForkStatus carries
// left_only. A file_change item carries command, the command item whose
// run the harness saw change its files. A file change's kind gains changed,
// a file the harness reports changed without saying how. A user-input
// question carries optional, set when the asker accepts it left unanswered.
// SpaceInfo carries hidden_from_threads, set by SpaceAction
// set_hidden_from_threads. The protocol adds the StopWatchingThreads command,
// and ThreadWakes' notify counts the threads watched rather than the watches.
//
// Version 31 (v0.4.5): the timeline gains the warning entry, and RuntimeNotice loses
// provider_message. The agent event stream and the timeline gain
// request_retry, and RuntimeNotice gains usage_limit_reached.
// SettingsPatch's title_generation_provider, title_generation_model and
// title_generation_profile_id become one title_generation, and Settings'
// title_generation is absent while no title model is chosen. Active threads
// are no longer arranged by hand: the ReorderActive command and thread
// metadata's active_order go, and SessionActivity gains last_activity_at.
// The protocol adds the ThreadTurnMarks query. It adds the SetDraftText and
// RestoreDraft commands, thread metadata gains draft_text, and the index
// lists the drafts on a client's screen and those that hold text. A thread no
// longer keeps a list of threads it may read: thread metadata loses
// references, ControlStatus loses references, the AddThreadReference and
// RemoveThreadReference commands and the ThreadReferenceAdded answer go, and
// RuntimeNotice loses reference_boundary_crossed. tcode_control keeps no
// grants: thread metadata loses control_grant and control_grant_requests,
// ControlStatus loses grant, source and pending_requests, Settings' control
// keeps only enabled, and the SetControlGrant and RespondControlGrant
// commands and the ControlDefaultGrant and ControlProjectGrant patches go.
// tcode_control records no reviews: the ReviewRecords query and
// RuntimeNotice's review_recorded go. ProvidersStatus gains acp_models, each
// installed ACP agent's own models; SetActiveAcpAgent gains model, and the
// RefreshAcpCatalog command lists an agent's models and options again.
// Collaborations: Settings gains collaborations, model_guides and control's
// agents, with the control_agents, save_collaboration, remove_collaboration
// and model_guide patches; thread metadata and SessionStatus gain
// collaboration_id, and thread metadata guide_for; the protocol adds the
// SetActiveCollaboration, ResearchModel and RefreshCollaborationTemplates
// commands and the CollaborationTemplates query; and InjectedChannel gains
// collaboration.
// FavoriteModel::Row and ToggleFavoriteModel gain acp_agent_id so ACP models
// can be starred per agent.
// ProviderKind gains Antigravity (wire name `antigravity`), which an older peer
// cannot decode because ProviderKind has no unknown fallback.
// Settings gains visualize, with the visualize_enabled patch.
// A command output frame holds the output's last rows and no history, and
// its lines_evicted counts every row before them.
//
// Version 32 (v0.4.7): SelectOption gains optional per-choice apply timing.
//
// Version 33 (v0.5.0): SessionStatus gains child_requests, what a lead's
// tcode_control children wait on; AgentEvent gains ChildRequestSettled, which
// the host records in a lead when a request a child put to it in a callback is
// settled. The timeline's rewind_failed entry gains checkpoint_id.
// SessionActivity gains asking, the harness's own subagents that wait on the
// user through the thread; the agent event stream's user_input_requested and
// PendingUserInput gain parent_item_id. Settings loses sidebar_provider_marks,
// and SettingsPatch its sidebar_provider_marks patch.
//
// Version 34 (v0.5.2): the machines of a group talk over `tcode/1`: Principal
// gains Machine (another machine of the group, which may send only
// Query::Machine with its MachineRequest and MachineResponse) and Viewer (a
// full device while the machine's group devices may only view). GroupAction
// gains SetLabel, SetAcceptThreads, SetAcceptProjects and SetDeviceAccess
// (GroupDeviceAccess); GroupInfo carries accept_threads and accept_projects,
// what the machine takes now, and device_access; GroupMachineInfo carries
// label, accepts_threads and accepts_projects; the group's roster carries each
// machine's label, and the state the members exchange over `tcode/group/1`
// each machine's label and what it accepts. Project moves: the MoveProject,
// ResumeProjectMove and CancelProjectMove (with force) commands, the
// ProjectMovePreview and MovedThread queries, the ProjectMoves topic with
// ProjectMovesReplaced, which carries the moves under way (ProjectMoveStatus)
// and how each move that ended in the host's run ended (EndedProjectMove with
// its MoveOutcome), and RuntimeError's move_left_behind. ScopeSnapshot carries
// view_only. Thread metadata carries remote_parent, remote_children and
// remote_watches, and started_by its machine; a ControlAction its
// actor_machine, and a ControlWatch its machine; Settings' control carries
// machines, with the ControlMachines patch. The command ControlRemoteChild
// reaches a thread's subagent on another machine. The agent event stream and
// the timeline gain thread_moved. The native transport gains the machine
// stream (the machine line and its machine_reply), the closed hello rejection
// and close code 5, access changed.
//
// Version 35 (v0.5.3): the index snapshot carries only threads that descend
// from no settled thread. IndexSummary gains settled_counts and
// outside_updated_at. SettledSessions, FindSettledSessions and ThreadFamily
// return the remaining threads as a SessionPage.
//
// Version 36 (v0.5.5): ItemContent gains PlanModeEntered (`plan_mode_entered`)
// with an optional `reason`. The RefreshModels command lists one native
// harness's models again.
//
// Unreleased: SessionStatus gains native_subagents (NativeSubagentStatus),
// carrying every provider-native subagent from the thread's full history so
// clients need not load older timeline pages to list earlier or still-running
// spawns.
pub const PROTOCOL_VERSION: u32 = 36;

#[cfg(test)]
mod tests;

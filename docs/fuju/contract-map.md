## Protocol cross-check

The following table indexes the pinned protocol by the C# module responsible for handling it. The names describe the baseline contract. They do not imply that a path has been exercised. See the verification record for results.

### Command (145)

| Owner | Baseline operations |
|---|---|
| `Host.Tools` | `TerminalInput`, `ResizeTerminal`, `ClearTerminal`, `PreviewReply`, `ShowPreviewHere`, `ReportPreviewTabs`, `ReportPreviewInput`, `SetTerminalHeight`, `ToggleTerminalPanel`, `CloseTerminalPanel` |
| `Host.Tools` | `RestartTerminal`, `NewTerminal`, `SplitTerminal`, `ActivateTerminal`, `CloseTerminal`, `CaptureTerminalSelection`, `RemoveTerminalContext`, `StopWatchingThreads` |
| `Host.SourceControl` | `SetHostToken`, `VerifyHostToken`, `RefreshHostCredentials`, `LinkPullRequest`, `UnlinkPullRequest`, `WatchPullRequest`, `SetPullRequestWatchesPaused`, `RefreshPullRequest`, `SetPullRequestFilesViewed`, `RunPullRequestAction` |
| `Host.SourceControl` | `StopStackRebase`, `EditPullRequestReviewDraft`, `RunGitAction`, `MergeWorktree`, `LoadBranches`, `CheckoutBranch` |
| `Host.Providers` | `ReloadProvider`, `SetProfileSecret`, `UpdateProfileSettings`, `CreateThirdPartyProfile`, `CreateAccountProfile`, `DeleteProfile`, `StartProviderLogin`, `SubmitProviderLoginCode`, `CancelProviderLogin`, `LogoutProvider` |
| `Host.Providers` | `RefreshProviderStatus`, `RefreshProviderUsage`, `CheckProviderVersions`, `UpdateProviders`, `CancelProviderUpdate`, `RefreshAcpRegistry`, `InstallAcpAgent`, `CancelAcpInstall`, `RemoveAcpAgent`, `AddCustomAcpAgent` |
| `Host.Providers` | `UpdateAcpAgent`, `RefreshModels`, `RefreshAcpCatalog`, `RefreshProviderPlugins`, `InstallProviderPlugin`, `UninstallProviderPlugin`, `SetProviderPluginEnabled`, `UpdateProviderPlugin`, `AddProviderMarketplace`, `RemoveProviderMarketplace` |
| `Host.Providers` | `ResolvePluginChallenge`, `CancelPluginOperation`, `StopPluginListing`, `ToggleFavoriteModel` |
| `Host.Remote` | `ControlRemoteChild`, `MoveProject`, `ResumeProjectMove`, `CancelProjectMove` |
| `Host.Sessions` | `OpenLatestSession`, `SetActiveAcpAgent`, `AddReviewComment`, `RemoveReviewComment`, `CycleProjectSort`, `SetProjectIcon`, `CreateProject`, `CreateNewProject`, `SetProjectRoot`, `ToggleProjectCollapsed` |
| `Host.Sessions` | `SettleChildren`, `SettleSession`, `SetFollowUp`, `SetParked`, `DismissSettleSuggestion`, `RevokeSelfSettle`, `CancelAgent`, `SetAutoSettle`, `UnsettleSession`, `PinSession` |
| `Host.Sessions` | `UnpinSession`, `ReorderPinned`, `ArchiveSession`, `UnarchiveSession`, `RenameSession`, `RegenerateSessionTitle`, `CancelTitleGeneration`, `ForkThread`, `MoveSession`, `DeleteSession` |
| `Host.Sessions` | `DeleteProject`, `MarkSessionUnread`, `MarkSessionRead`, `StartDraft`, `StartScratchDraft`, `SetDraftWorkspace`, `RestoreDraft`, `SetDraftText`, `SendTurn`, `ScheduleTurn` |
| `Host.Sessions` | `ConfirmRelayAndSend`, `Steer`, `SteerQueued`, `DropQueued`, `MoveQueued`, `RetryTurn`, `Interrupt`, `ForceTerminate`, `StopBackgroundTask`, `MoveToBackground` |
| `Host.Sessions` | `CompactContext`, `SetGoal`, `ClearGoal`, `RespondApproval`, `RespondUserInput`, `SetActiveModel`, `SetActiveCollaboration`, `ResearchModel`, `RefreshCollaborationTemplates`, `SetActiveOption` |
| `Host.Sessions` | `RewindTurn`, `PreviewRewind`, `UndoRewind`, `OpenRewoundBranch` |
| `Host.Protocol, Host.Settings, Host.History` | `ApplyPendingRelaunch`, `ShutdownAllAndFlush`, `MeasureDiskUsage`, `SetSidebarCollapsed`, `ResetSettings`, `WriteRelaunchMarker`, `ClearRelaunchMarker`, `StartExternalImport`, `PatchSettings` |

### Query (38)

| Owner | Baseline operations |
|---|---|
| `Host.Tools` | `ComputerUsePermissions`, `ControlActivity` |
| `Host.SourceControl` | `ListActiveWorkspace`, `GenerateCommitMessage`, `LoadGitDiff`, `BrowseIconImages`, `BrowseDirectories`, `ReadIconImage`, `ReadImagePreview`, `ReadProjectIcon`, `ReadFileBytes`, `ReadFilePreview` |
| `Host.SourceControl` | `SaveAttachment`, `RemoveUserFile`, `BeginUpload`, `WriteUpload`, `DiscardUpload`, `PullRequest` |
| `Host.Providers` | `NativeMcpServers` |
| `Host.Remote` | `Hosting`, `Machine`, `ProjectMovePreview`, `MovedThread` |
| `Host.Sessions` | `ArchivedSessions`, `SettledSessions`, `FindSettledSessions`, `ThreadFamily`, `CollaborationTemplates` |
| `Host.Protocol, Host.Settings, Host.History` | `Ping`, `SessionHistoryPage`, `ScanExternalHistory`, `RenderThreadExport`, `SearchSessionContent`, `ReadItemOutput`, `ThreadAnchorTurn`, `ThreadTurnMarks`, `ReadItemImage`, `ReadItemImagePreview` |

### Topic (20)

| Owner | Baseline operations |
|---|---|
| `Host.Tools` | `Terminal`, `CommandOutput`, `Preview`, `PreviewSession`, `DevServers` |
| `Host.SourceControl` | `GitStatus` |
| `Host.Providers` | `Providers` |
| `Host.Remote` | `Hosting`, `ProjectMoves` |
| `Host.Sessions` | `SessionStatus`, `SessionPlan`, `Index`, `SpaceIndex` |
| `Host.Protocol, Host.Settings, Host.History` | `SessionEvents`, `Scope`, `Settings`, `RuntimeEvents`, `ExternalImport`, `StorageMigration`, `DiskUsage` |

### Nested operations and events

| C# boundary | Baseline contract | Members |
|---|---|---|
| `Host.Providers → Core.Timeline` | AgentEvent (59) | `TurnRetry`, `ProviderRelay`, `RelayUndone`, `ProviderOptions`, `SessionStarted`, `SessionModel`, `ServedModel`, `TurnStarted`, `TurnAccepted`, `McpServersNotAttached` |
| `Host.Providers → Core.Timeline` | AgentEvent (59) | `BackgroundTasksChanged`, `BackgroundTaskList`, `SettingsApplied`, `TurnChangesUpdated`, `TurnCheckpoint`, `SteerCheckpoint`, `CheckpointsCleared`, `RewindUndoClosed`, `RewindAvailability`, `RewindPreviewed` |
| `Host.Providers → Core.Timeline` | AgentEvent (59) | `RewindCompleted`, `RewindFailed`, `RewindUndone`, `RewindUndoFailed`, `TurnCompleted`, `ItemStarted`, `ItemUpdated`, `ItemCompleted`, `ItemBackgrounded`, `SteerRequested` |
| `Host.Providers → Core.Timeline` | AgentEvent (59) | `SteerAccepted`, `SteerRejected`, `Delta`, `ApprovalRequested`, `ApprovalResolved`, `UserInputRequested`, `UserInputResolved`, `TokenUsage`, `ProviderCommands`, `ProviderModels` |
| `Host.Providers → Core.Timeline` | AgentEvent (59) | `ContextCompacted`, `ContextWindowChanged`, `SettingsKept`, `SessionMoved`, `ThreadMoved`, `WorktreeRequested`, `WorktreeResolved`, `ControlAction`, `ChildRequestSettled`, `UnreadableRecord` |
| `Host.Providers → Core.Timeline` | AgentEvent (59) | `RecordWithheld`, `PlanUpdated`, `GoalUpdated`, `Warning`, `RequestRetry`, `ProviderStartFailed`, `Error`, `UsageLimitReached`, `SessionClosed` |
| `Host.Sessions → Host.Providers` | SessionCommand (20) | `SendTurn`, `RetryTurn`, `Interrupt`, `RespondApproval`, `RespondUserInput`, `Steer`, `SetOption`, `StopBackgroundTask`, `MoveTo`, `RespondWorktree` |
| `Host.Sessions → Host.Providers` | SessionCommand (20) | `MoveToBackground`, `ApplySettings`, `Rewind`, `PreviewRewind`, `UndoRewind`, `Compact`, `SetGoal`, `ClearGoal`, `ReadAccountUsage`, `Shutdown` |
| `Host.Protocol → Client.Replica` | ServerEvent (37) | `TerminalFrame`, `TerminalDelta`, `CommandOutputReplaced`, `CommandOutputDelta`, `PreviewRequest`, `PreviewRequestCancelled`, `PreviewRenderingReplaced`, `PreviewSessionReplaced`, `DevServersReplaced`, `SessionEvent` |
| `Host.Protocol → Client.Replica` | ServerEvent (37) | `SessionStatusReplaced`, `SessionUsageChanged`, `SessionPlanReplaced`, `ProvidersReplaced`, `ProviderUsageChanged`, `GitStatusReplaced`, `IndexUpsertSession`, `IndexUpsertProject`, `IndexSummaryReplaced`, `IndexActivitiesChanged` |
| `Host.Protocol → Client.Replica` | ServerEvent (37) | `IndexUnchanged`, `IndexRemoveSession`, `IndexRemoveProject`, `SettingsReplaced`, `HostingReplaced`, `LastVisitedChanged`, `Runtime`, `RewindPrefill`, `SessionSnapshot`, `SessionHistoryError` |
| `Host.Protocol → Client.Replica` | ServerEvent (37) | `IndexSnapshot`, `ScopeSnapshot`, `SettingsSnapshot`, `ExternalImportStatusReplaced`, `StorageMigrationReplaced`, `DiskUsageReplaced`, `ProjectMovesReplaced` |
| `Host.Groups` | GroupAction (9) | `Create`, `Join`, `Leave`, `RemoveMachine`, `Admit`, `SetLabel`, `SetAcceptThreads`, `SetAcceptProjects`, `SetDeviceAccess` |
| `Host.Hosting` | SpaceAction (10) | `Create`, `Rename`, `Delete`, `SetProjects`, `RegenerateLink`, `SetLinkEnabled`, `MoveMember`, `RemoveMember`, `SetPolicy`, `SetHiddenFromThreads` |
| `Host.Hosting` | HostingAction (6) | `State`, `SetEnabled`, `NewInvitation`, `RevokeDevice`, `Spaces`, `Group` |
| `Host.Reviews` | PullRequestRead (10) | `Files`, `FileText`, `Conversation`, `ThreadReplies`, `ViewedFiles`, `Media`, `LabelCandidates`, `ReviewerCandidates`, `ActionState`, `StackState` |
| `Host.Reviews` | PullRequestAction (19) | `Comment`, `SubmitReview`, `ReplyToThread`, `ResolveThread`, `React`, `EditComment`, `Edit`, `SetLabels`, `SetReviewers`, `ReadyForReview` |
| `Host.Reviews` | PullRequestAction (19) | `ConvertToDraft`, `Close`, `Reopen`, `Revert`, `UpdateBranch`, `Merge`, `DisableAutoMerge`, `MergeStack`, `RebaseStack` |
| `Host.Groups` | MachineRequest (10) | `Ping`, `Control`, `Callback`, `ReportTaken`, `MovePreflight`, `MoveBegin`, `MoveChunk`, `MoveCommit`, `MoveAbort`, `MoveStatus` |
| `Host.Preview` | PreviewRequest (12) | `Open`, `Navigate`, `Status`, `Evaluate`, `Click`, `Type`, `Resize`, `Press`, `Scroll`, `WaitFor` |
| `Host.Preview` | PreviewRequest (12) | `Snapshot`, `Screenshot` |
| `Host.Settings` | SettingsPatch (44) | `SourceControlHost`, `RemoveSourceControlHost`, `Language`, `ThemeMode`, `WordWrapDiffs`, `SkipDeleteConfirmation`, `LiveCommandPanelDisabled`, `ProviderUpdateChecksDisabled`, `InactiveFrameThrottleDisabled`, `ScrollToLatestOnSend` |
| `Host.Settings` | SettingsPatch (44) | `ShortenLongCommands`, `ResumeOnLimitReset`, `BackgroundCommandsOnSteer`, `AutoSettleAfterDays`, `AutoSettleOnMerge`, `ProjectSettlement`, `ProjectMergeMethod`, `RemoveAgentCreditsOnMerge`, `OrchestrateChildApproval`, `OrchestrateChildWorktrees` |
| `Host.Settings` | SettingsPatch (44) | `ComputerUseEnabled`, `ComputerUseImageMode`, `ComputerUseAllowInput`, `ComputerUseShowAgentCursor`, `BrowserEnabled`, `BrowserHomeUrl`, `BrowserAllowEvaluate`, `ControlEnabled`, `ControlMachines`, `ControlAgents` |
| `Host.Settings` | SettingsPatch (44) | `VisualizeEnabled`, `SaveCollaboration`, `RemoveCollaboration`, `ModelGuide`, `SettlementAutomation`, `TitleGeneration`, `SidebarLayout`, `RemoteHostingEnabled`, `Traverse`, `RemoteHostName` |
| `Host.Settings` | SettingsPatch (44) | `LastProject`, `NewProjectDir`, `ProjectStart`, `ProjectStartCustom` |

### Additions after the baseline

`session_status.injected_tools.servers` may include `listing_requested` on each attached server. The first authorized `tools/list` request sets it for that launch. Clients hide the status when the field is absent. Relaunching the harness clears the information.

`preview_rewind` and `rewind_turn` accept an optional `last_seen_checkpoint` alongside the target `checkpoint_id`. The host rejects a stale view before dispatching either operation. A return across a relay does not forward the new provider's ID to the previous provider. Existing callers can omit the field.

An optional `profile_id` on `refresh_models` selects the account to probe. Omitting it keeps the existing provider-wide command. Full peers see loading and errors for additional accounts and ACP in `catalog_status`, keyed by account ID or `acp:<agent ID>`. The provider-keyed fields retain their original shape. A failed refresh preserves the last usable catalog.

[Main at 5ecd08a7](https://github.com/Tryanks/tcode/tree/5ecd08a77e9a6bf05bb0630eb1ade7abf20bc0a6) also has `AskSideQuestion`, the private `SideAnswer` reply and the `side_questions` session flag. See [P55](providers-map.md). The host checks access both before dispatch and before returning the answer. The command has no durable receipt and cannot be replayed on reconnect.

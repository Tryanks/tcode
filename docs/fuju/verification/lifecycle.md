# Threads and data

[Original behavior and acceptance steps](../lifecycle-map.md) · [Environments and status definitions](README.md) · [Gallery](../../fuju-comparison/README.md)

### L01

**Live exercise** · Existing directories resolve on the selected host and reuse the project ID. New projects require a single folder name under the chosen or configured parent.

In a disposable Linux home, opened North and North/. through the running host and got one ID. Created Station West under the configured parent. A missing directory and a name with a parent component returned invalid_project_root. Opened an existing root from the mounted grouped sidebar.

Implementation · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs) · [ProjectChooser.cs](../../../src/Tcode/ProjectChooser.cs) · [ProjectChooserView.cs](../../../src/Tcode/ProjectChooserView.cs)

Checks · [ProjectTests.cs](../../../tests/Host/Sessions/ProjectTests.cs) · [SessionCommandTests.cs](../../../tests/Host/Sessions/SessionCommandTests.cs) · [SidebarIntegrationTests.cs](../../../tests/UI/SidebarIntegrationTests.cs)

### L02

**Live exercise** · Quick chat creates a scratch draft in the host's dated Documents/Tcode directory. Each date shares one project root.

Kept text in two quick chats and verified the same Documents/Tcode date and project. Switched the isolated process from GMT−12 to UTC+14 at the same instant. The next chat used the following day's directory under the same project.

Implementation · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs) · [HostFiles.cs](../../../src/Host/SourceControl/HostFiles.cs)

Checks · [SessionCommandTests.cs](../../../tests/Host/Sessions/SessionCommandTests.cs)

### L03

**Live exercise** · Project presentation supports activity or name ordering and managed PNG overrides. Collapse state persists per project.

Replaced one managed 48 px PNG with a second, compared stored bytes, reset it and checked removal. Switched name and activity sorting, collapsed one project and reopened the host. The saved project state remained.

Implementation · [ProjectArtwork.cs](../../../src/Tcode/ProjectArtwork.cs) · [ProjectIconPicker.cs](../../../src/Tcode/ProjectIconPicker.cs) · [SidebarProjectActions.cs](../../../src/Tcode/SidebarProjectActions.cs) · [Sidebar.cs](../../../src/Tcode/Sidebar.cs) · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs)

Checks · [ProjectTests.cs](../../../tests/Host/Sessions/ProjectTests.cs) · [SidebarIntegrationTests.cs](../../../tests/UI/SidebarIntegrationTests.cs)

### L04

**Live exercise** · Changing the root can move files or reconnect an existing directory. Rebasing updates paths, merges into an existing project and retries stranded queues. Running threads block the change.

Moved real files, including a thread under night, then reconnected to the second project's root. Checked relative paths after reopening. Stranded a Claude Code 2.1.346 prompt on a missing path, repaired the root, observed the original prompt in the new directory and tried moving the project during inference. It returned project_busy. Held-queue and destination permission checks used a controlled turn.

Implementation · [ProjectRootDialog.cs](../../../src/Tcode/ProjectRootDialog.cs) · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs) · [ProjectCopy.cs](../../../src/Host/Sessions/ProjectCopy.cs)

Checks · [ProjectTests.cs](../../../tests/Host/Sessions/ProjectTests.cs)

### L05

**Live exercise** · Moving a thread locally changes project and cwd. Drafts, archived threads, mirrors and owned worktrees have restrictions. Handoff carries context when native continuation fails.

Moved an idle Claude Code thread across two directories. The next request included the new directory and prior goal and answer. Moving the same thread during inference, while archived, as a draft or in an owned checkout failed. A supplied native mirror was read-only. OpenCode 2.5.1 separately retained its native cursor after moving and restarting.

**Limits** · The mirror was seeded. The Claude model endpoint was local.

Implementation · [ThreadManagement.cs](../../../src/Tcode/ThreadManagement.cs) · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs)

Checks · [ProjectTests.cs](../../../tests/Host/Sessions/ProjectTests.cs) · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs) · [AgentLifecycleTests.cs](../../../tests/Host/Sessions/AgentLifecycleTests.cs)

### L06

**Live exercise** · Draft reuse matches project, cwd and space device. Nonempty text keeps drafts across visits and restarts. Clearing text removes the stored draft and recently deleted drafts can be restored while their project exists.

Two device identities on a shared project got independent East and West drafts. Verified exact cwd reuse, a separate subfolder, owner isolation, full-access delete and restore, and clearing the second draft through three host restarts. The cleared row was still in SQLite in the first run. Fixed it and checked the store as well as the visible list. Recovered Japanese text via Undo in Fuju.

**Limits** · The two scoped peers here were local host clients.

Implementation · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs) · [ProfileStore.cs](../../../src/Host/Storage/ProfileStore.cs) · [ThreadUndo.cs](../../../src/Tcode/ThreadUndo.cs) · [MessageDraft.cs](../../../src/Tcode/MessageDraft.cs)

Checks · [SessionCommandTests.cs](../../../tests/Host/Sessions/SessionCommandTests.cs) · [SessionIndexTests.cs](../../../tests/Host/Sessions/SessionIndexTests.cs) · [ProfileStoreTests.cs](../../../tests/Host/Storage/ProfileStoreTests.cs) · [ThreadUndoTests.cs](../../../tests/UI/ThreadUndoTests.cs)

### L07

**Live exercise** · Draft defaults prefer project history and then recent accounts. Model, ACP selection, remembered effort, permission defaults and cached commands affect the first turn.

Established a real Claude Code command and skill cache. Supplied a newer conversation under a second account. A local draft used the project’s account, low effort and plan permission. A new project chose the other account with no borrowed commands or permission. Changing the first model recovered high effort and preserved an explicit permission choice. Also switched two OpenCode ACP catalogs before launch.

**Limits** · The newer account’s history was supplied to the Linux host.

Implementation · [SessionSelection.cs](../../../src/Host/Sessions/SessionSelection.cs) · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs) · [ProviderCatalog.cs](../../../src/Host/Providers/ProviderCatalog.cs) · [ConversationModels.cs](../../../src/Tcode/ConversationModels.cs)

Checks · [SessionSelectionTests.cs](../../../tests/Host/Sessions/SessionSelectionTests.cs)

### L08

**Live exercise** · First send can prepare and seed a new worktree. Draft commit publishes an empty history snapshot and stores thread metadata under the same ID.

Used a real Git repo with both ignored and tracked files. A nonexistent base failed before admission and kept the text, ID and empty history. Retried on main. Claude Code 2.1.346 reported the checkout path. Only the selected ignored file and tracked files arrived. Deleting the checkout left the original intact.

Implementation · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs) · [TurnInput.cs](../../../src/Host/Sessions/TurnInput.cs) · [WorktreeCommands.cs](../../../src/Host/SourceControl/WorktreeCommands.cs) · [WorktreeSeeds.cs](../../../src/Host/SourceControl/WorktreeSeeds.cs)

Checks · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs) · [SessionSelectionTests.cs](../../../tests/Host/Sessions/SessionSelectionTests.cs)

### L09

**Live exercise** · Attachment admission distinguishes supported images and media types from ordinary files. Managed uploads belong to one thread with offset checks and discard.

Started three same-name uploads, stopped two halfway through, discarded one, rejected a stale offset and writes and discards from the wrong thread. Resumed with exact bytes. Deleting one thread removed just its copy. A real Claude Code request carried both text/plain and image/png.

Implementation · [HostFiles.cs](../../../src/Host/SourceControl/HostFiles.cs) · [AttachmentUpload.cs](../../../src/Tcode/AttachmentUpload.cs) · [ConversationAttachments.cs](../../../src/Tcode/ConversationAttachments.cs) · [TurnInput.cs](../../../src/Host/Sessions/TurnInput.cs)

Checks · [HostFilesTests.cs](../../../tests/Host/SourceControl/HostFilesTests.cs) · [SessionCommandTests.cs](../../../tests/Host/Sessions/SessionCommandTests.cs)

### L10

**Live exercise** · Message assembly includes terminal context, review comments and files. A missing attachment stops the send. Skill names use slash form on the wire when also listed as commands.

Read Gate 413 from a live bash PTY. Captured it with an old-side review excerpt, text file and PNG. Removing the PNG refused admission with file_unreadable and left both draft contexts intact. After restoring it, inspected two Claude Code 2.1.346 requests. Only the first user message included each excerpt and the transcript kept both attachment paths. Claude Code listed rail-time as both a command and a skill. Sent $rail-time from a cold draft, verified expansion of the unique skill instruction in the request and the original dollar notation in history.

**Limits** · The missing path was exercised through the host API.

Implementation · [TurnInput.cs](../../../src/Host/Sessions/TurnInput.cs) · [TerminalWorkspaces.cs](../../../src/Host/Tools/Terminals/TerminalWorkspaces.cs) · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs) · [MessageDraft.cs](../../../src/Tcode/MessageDraft.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs)

Checks · [SessionCommandTests.cs](../../../tests/Host/Sessions/SessionCommandTests.cs) · [TerminalTests.cs](../../../tests/Host/Tools/TerminalTests.cs) · [MessageDraftTests.cs](../../../tests/UI/MessageDraftTests.cs)

### L11

**Live exercise** · The thread roster separates pinned, active and settled threads, ranks attention and activity, and groups children with leads. Settled pages, fuzzy title search and families respect the viewer's project scope.

Queried a four-member family by the grandchild. Paged 79 settled threads in batches of 24 with five IDs sharing each timestamp. The list matched all 79 IDs in order. A mixed-script fuzzy query found the 75th. Opened the off-index shelf and followed child links. Replaced the separate group date sort with the same attention, pin and activity order as the personal list.

**Limits** · The 79 conversations were seeded. The two-host drag used real local iroh connections.

Implementation · [SessionIndex.cs](../../../src/Host/Sessions/SessionIndex.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs) · [Sidebar.cs](../../../src/Tcode/Sidebar.cs) · [Machines.cs](../../../src/Tcode/Machines.cs) · [ThreadBrowser.cs](../../../src/Tcode/ThreadBrowser.cs) · [AgentPanel.cs](../../../src/Tcode/AgentPanel.cs)

Checks · [SessionIndexTests.cs](../../../tests/Host/Sessions/SessionIndexTests.cs) · [SidebarIntegrationTests.cs](../../../tests/UI/SidebarIntegrationTests.cs) · [CompactAgentNavigationTests.cs](../../../tests/UI/CompactAgentNavigationTests.cs) · [AgentPanelTests.cs](../../../tests/UI/AgentPanelTests.cs) · [GroupThreadOrderTests.cs](../../../tests/UI/GroupThreadOrderTests.cs)

### L12

**Live exercise** · Pinning promotes a settled thread, retains manual order and prevents auto-settlement. Reordering uses sortable keys across hosts.

On Linux paired two actual iroh hosts with identical review IDs and the same title Day trip. Dragged the Studio pin below the laptop pin, confirmed the latter’s original key and both hosts’ records. Closed and restarted both stores before settling the first and unpinning the other. In a separate host run, pinning a settled conversation reactivated it. Reversed two unpins together and recovered the original order after undoing settlement.

**Limits** · Local loopback only.

Implementation · [ArrangeThreads.cs](../../../src/Tcode/ArrangeThreads.cs) · [Sidebar.cs](../../../src/Tcode/Sidebar.cs) · [Machines.cs](../../../src/Tcode/Machines.cs) · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs) · [ThreadUndo.cs](../../../src/Tcode/ThreadUndo.cs)

Checks · [GroupThreadOrderTests.cs](../../../tests/UI/GroupThreadOrderTests.cs) · [ThreadManagementTests.cs](../../../tests/Host/Sessions/ThreadManagementTests.cs) · [ThreadUndoTests.cs](../../../tests/UI/ThreadUndoTests.cs) · [SidebarIntegrationTests.cs](../../../tests/UI/SidebarIntegrationTests.cs)

### L13

**Live exercise** · Read markers advance through a supplied timestamp. A user can mark unread again. Visiting before history arrives leaves the thread unread.

Marked a thread unread, sent an older receipt, caught up, then sent the older receipt again. The marker did not move back. Appended a canonical user event and resent the old receipt. The new activity stayed unread. Separately opened, left and reloaded a cold history through a paired client.

**Limits** · The controlled delayed history test checks cancellation and reload. It does not instrument the remote OS foreground switch.

Implementation · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs) · [Sidebar.cs](../../../src/Tcode/Sidebar.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs)

Checks · [ThreadManagementTests.cs](../../../tests/Host/Sessions/ThreadManagementTests.cs) · [OriginalStreamTests.cs](../../../tests/UI/OriginalStreamTests.cs) · [ReplicaTests.cs](../../../tests/UI/ReplicaTests.cs)

### L14

**Live exercise** · First-message titles start with a fallback and can use a configured model or thread account. Regeneration uses the original goal and recent context. Cancellation and rename protection guard later changes.

Claude Code 2.1.346 ran the default Haiku title request with a real PNG. Held the response and saw the shortened first line. Regenerated via the configured Opus model after adding 35 long Unicode entries. Checked original goal, recent question, recent answer, truncation and image on the wire. Cancelled one request and renamed during the next. Neither late result replaced the chosen title.

**Limits** · The helper models used local responses. The extra history was supplied.

Implementation · [SessionTitles.cs](../../../src/Host/Sessions/SessionTitles.cs) · [ProviderModule.cs](../../../src/Host/Providers/ProviderModule.cs) · [ThreadManagement.cs](../../../src/Tcode/ThreadManagement.cs)

Checks · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs)

### L15

**Live exercise** · Archive and restore act on descendants. Restore follows the matching archive timestamp and preserves separately archived children. Sharing facts can change as other users of a worktree leave.

Archived one child separately, then its lead. Reopened storage and restored the lead, sibling and grandchild only. The separate child stayed archived through another restart. Moved a nested checkout user out, in and out again and checked the sharing flag. Reopened the original pane via Undo in Fuju.

Implementation · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs) · [ThreadUndo.cs](../../../src/Tcode/ThreadUndo.cs) · [SettingsArchive.cs](../../../src/Tcode/SettingsArchive.cs)

Checks · [ThreadManagementTests.cs](../../../tests/Host/Sessions/ThreadManagementTests.cs) · [ProjectTests.cs](../../../tests/Host/Sessions/ProjectTests.cs) · [ArchiveIntegrationTests.cs](../../../tests/UI/ArchiveIntegrationTests.cs) · [ThreadUndoTests.cs](../../../tests/UI/ThreadUndoTests.cs)

### L16

**Live exercise** · Thread deletion removes descendants, watches, logs and uploads. Optional worktree removal protects shared paths. Project removal includes the associated thread families.

Removed the disposable north project with an archived descendant and an uploaded file. Reopening retained the other project, its two sessions and files in the checkout. Descendant uploads were gone. In the Claude worktree run, deleting with explicit cleanup removed the Git checkout and kept the original repo. Checked both choices in the mounted UI.

**Limits** · The cross-project sharing fixture used an ordinary nested directory. Owned checkout cleanup used a real Git worktree.

Implementation · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs) · [HostFiles.cs](../../../src/Host/SourceControl/HostFiles.cs) · [WorktreeCommands.cs](../../../src/Host/SourceControl/WorktreeCommands.cs) · [ThreadManagement.cs](../../../src/Tcode/ThreadManagement.cs)

Checks · [ProjectTests.cs](../../../tests/Host/Sessions/ProjectTests.cs) · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs) · [ThreadDeletionTests.cs](../../../tests/UI/ThreadDeletionTests.cs)

### L17

**Live exercise** · Manual settlement waits for blocking work, detaches that thread, ends PR watches, removes its pin and checks idle terminals. Reopening and new activity reactivate it.

Two live Claude Code conversations and two shells on Linux. The host rejected settlement at a question. After answering I settled Rome, saw its watch and pin clear and its shell exit. London kept its shell and CLI session through a second turn. Reopened Rome manually and by sending a new prompt, verified a second session start.

**Limits** · Local model responses. The review watch was supplied as state.

Implementation · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs) · [SessionModule.cs](../../../src/Host/Sessions/SessionModule.cs) · [TerminalWorkspaces.cs](../../../src/Host/Tools/Terminals/TerminalWorkspaces.cs) · [CompactThreadSwipe.cs](../../../src/Tcode/CompactThreadSwipe.cs) · [ThreadUndo.cs](../../../src/Tcode/ThreadUndo.cs)

Checks · [ThreadManagementTests.cs](../../../tests/Host/Sessions/ThreadManagementTests.cs) · [TerminalTests.cs](../../../tests/Host/Tools/TerminalTests.cs) · [ThreadUndoTests.cs](../../../tests/UI/ThreadUndoTests.cs)

### L18

**Live exercise** · Automation levels cover off, suggest and explicit signals. Project overrides distinguish inherited and disabled inactivity, merge rules and per-thread holds. Timing uses actual activity, queued-start grace and latest linked PR status.

Ran the Linux application host against 16 conversations in two disk-backed projects. Equal age and merge times settled only South. A closed review settled North unless followed by a human turn. A pin, scheduled prompt, unsettled child, open review and recent turn survived changing policies and restarting. Settled the child and removed the project override to observe both releases.

**Limits** · Backdated records and supplied review snapshots. No live review refresh in this run.

Implementation · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs) · [HostSettings.cs](../../../src/Host/Preferences/HostSettings.cs) · [SettingsThreadRules.cs](../../../src/Tcode/SettingsThreadRules.cs)

Checks · [ThreadManagementTests.cs](../../../tests/Host/Sessions/ThreadManagementTests.cs)

### L19

**Live exercise** · Follow-up notes, parking and dismissal affect suggestions and automatic settlement. Self-settle grants require a consent quote and support revocation. A human turn withdraws the grant.

In the same Linux run edited the note Send tickets without resetting the follow-up time, parked, changed off to suggest, dismissed one suggestion, withdrew a pending grant before setting its review to merged. Enabled explicit signals and reopened the profile. Removing the follow-up and parking released two conversations, dismissal and revocation persisted.

**Limits** · Host commands and supplied grant and review state.

Implementation · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs) · [ControlThreads.cs](../../../src/Host/Tools/Control/ControlThreads.cs) · [CompactThreadActions.cs](../../../src/Tcode/CompactThreadActions.cs) · [ChatHeader.cs](../../../src/Tcode/ChatHeader.cs)

Checks · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs) · [ThreadManagementTests.cs](../../../tests/Host/Sessions/ThreadManagementTests.cs)

### L20

**Live exercise** · Launch records a distinct generation, model, profile, cwd, options and registered tools. Late exits affect their own process. A failed start keeps the prompt queued.

With a real Linux Claude Code binary I started in a missing directory, checked the held prompt and repaired the project path. Traced the North and South starts, each with sonnet 4.6, default account, no overrides and four attached MCP endpoints. Fired the old exit and error callbacks during the South reply. That turn completed and a third prompt used South without another launch.

**Limits** · Local model endpoint and delayed callbacks injected at the provider boundary.

Implementation · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs) · [SessionModule.cs](../../../src/Host/Sessions/SessionModule.cs) · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs)

Checks · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs) · [SessionSelectionTests.cs](../../../tests/Host/Sessions/SessionSelectionTests.cs) · [ThreadManagementTests.cs](../../../tests/Host/Sessions/ThreadManagementTests.cs)

### L21

**Live exercise** · Subscriptions let several clients watch one conversation. Parking and idle shutdown retain work across switches and release idle resources. Cold repair closes abandoned turns and unowned background work.

Linux, Claude Code. Removed the last viewer while streaming, caught up on the other, then unsubscribed. The actual child was alive at minute 58 and exited after 1 h 0.93 s. One fresh process accepted a single next turn. In another run the app host exited abruptly mid-stream. Reopening its SQLite profile closed the abandoned turn once as interrupted, accepted a new reply and survived a second cold read.

**Limits** · Actual wall clock, CLI, loopback replies and processes. Recovery of abandoned worker tasks is also covered with recorded provider events.

Implementation · [SessionModule.cs](../../../src/Host/Sessions/SessionModule.cs) · [SessionTimeline.cs](../../../src/Host/Sessions/SessionTimeline.cs) · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs)

Checks · [ThreadManagementTests.cs](../../../tests/Host/Sessions/ThreadManagementTests.cs) · [SessionSelectionTests.cs](../../../tests/Host/Sessions/SessionSelectionTests.cs) · [PaneSubscriptionsTests.cs](../../../tests/UI/PaneSubscriptionsTests.cs)

### L22

**Live exercise** · Queued deliveries retain identity, author, space, origin, options, files, deadlines and report references. Acceptance records only the matching submission. Queue changes move, drop or steer an eligible item.

Ran Claude Code on Linux. Disconnected East during its first turn, queued from West and East, moved round2 ahead of round1, removed round3, joined West and disconnected during acceptance. Resent round1 after reconnecting with the original key. Exactly three accepted records in the order 0, 2, 1 with East, East, West authors. Final queue empty.

**Limits** · Separate peer identities on the host API. Model replies served locally.

Implementation · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs) · [TurnInput.cs](../../../src/Host/Sessions/TurnInput.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs) · [HistoryModule.cs](../../../src/Host/History/HistoryModule.cs) · [ConversationQueue.cs](../../../src/Tcode/ConversationQueue.cs)

Checks · [SessionCommandTests.cs](../../../tests/Host/Sessions/SessionCommandTests.cs) · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs) · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs)

### L23

**Live exercise** · Scheduled sends accept delays or absolute deadlines and wake watched or parked sessions. Reordering and deadline handling affect when a pending item can run.

Created a Linux Git repo with station.local explicitly included and quiet.local ignored. Scheduled a draft in a new worktree, detached the subscription, then sent a later immediate prompt through Claude Code. Verified the two acceptance times, live CLI cwd, included and excluded files. Cancelled a separate absolute timer. Deleted the isolated checkout and verified the original.

**Limits** · Local model responses.

Implementation · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs) · [TurnInput.cs](../../../src/Host/Sessions/TurnInput.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs) · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs)

Checks · [SessionCommandTests.cs](../../../tests/Host/Sessions/SessionCommandTests.cs) · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs) · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs)

### L24

**Live exercise** · Steering distinguishes requests from provider acceptance. Rejection after turn end and process loss return undelivered instructions to the queue with their original delivery key.

Held an actual Claude Code model response, added one instruction directly from East and one from West via the queue. The CLI received both and acknowledged their original keys and authors. During a later response, forced termination before acceptance. Observed one rejection and the original s3 in the queue. Its single later acceptance was still attributed to West.

**Limits** · Local responses. Forced exit at the host command boundary.

Implementation · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs) · [SessionEvents.cs](../../../src/Host/Sessions/SessionEvents.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs) · [ClaudeSession.cs](../../../src/Host/Providers/ClaudeSession.cs)

Checks · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs) · [ThreadManagementTests.cs](../../../tests/Host/Sessions/ThreadManagementTests.cs)

### L25

**Live exercise** · Interrupt and force termination handle start and live states. Interrupt pauses PR watches and cancels preview and feedback tasks. Stopping an unresponsive process can return unsent content. Stopping remains visible until the turn ends.

Ran a disposable ACP process deliberately blocked at initialization and retrieved the exact undelivered prompt through interrupt. The process exited before send. Started again and blocked the response with a child still running. Verified session/cancel, stopping status and review watch pause. Force-terminated, inspected both recorded process IDs and confirmed the interrupted state.

**Limits** · Linux disposable C# ACP process and supplied watch metadata. The tree check treated a zombie as exited.

Implementation · [TurnCommands.cs](../../../src/Host/Sessions/TurnCommands.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs) · [AcpSession.cs](../../../src/Host/Providers/AcpSession.cs) · [ProviderSession.cs](../../../src/Host/Providers/ProviderSession.cs)

Checks · [SessionCommandTests.cs](../../../tests/Host/Sessions/SessionCommandTests.cs) · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs)

### L26

**Live exercise** · Background controls move supported commands out of the foreground, list and stop native tasks, and optionally background commands blocking a steer. Settings changes can wait for outstanding work.

On Linux with Claude Code, steered a foreground wait twice. With the preference off it stayed in the foreground until moved manually. With it on a listed job appeared on steer. Stopped each by native ID and checked that no job remained. Selected Opus while Sonnet was still serving, checked pending status, then verified the next request actually carried the new model and cleared pending. In a separate active fork run stopped the task after turn completion. An immediate message showed settings_kept while the CLI drained. The next prompt used Opus and pending cleared. Also stopped one Codex command from a pair, then all remaining jobs.

**Limits** · The CLIs spawned real processes. Responses were local.

Implementation · [TurnCommands.cs](../../../src/Host/Sessions/TurnCommands.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs) · [ClaudeSession.cs](../../../src/Host/Providers/ClaudeSession.cs)

Checks · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs) · [OpenCodeTests.cs](../../../tests/Host/Providers/OpenCodeTests.cs) · [InterruptedInputTests.cs](../../../tests/UI/InterruptedInputTests.cs)

### L27

**Live exercise** · Native retry requires the current retryable turn and live provider. Rate-limit reset deduplicates profile notices and can schedule a resume. Queued work waits through retry until completion or cancellation.

Sent a server overload through the real Codex CLI on Linux. Rejected a stale turn ID before and after retry. Once retry began a second client queued a new prompt. Received the original prompt once per attempt and the follow-up once. Sending a new prompt instead of accepting a manual retry also invalidated the old ID. Replayed one reset across two threads of a profile. Saw one notice, no send with resume off and one real Claude Code follow-up on the scheduled second with it on. Fixed warnings and expired deadlines causing unwanted resumes.

**Limits** · A local HTTP 429 without a CLI reset event produced an error only. Used a recorded deadline for the timed run and recorded events for countdown cancellation.

Implementation · [TurnCommands.cs](../../../src/Host/Sessions/TurnCommands.cs) · [SessionEvents.cs](../../../src/Host/Sessions/SessionEvents.cs) · [CodexEvents.cs](../../../src/Host/Providers/CodexEvents.cs) · [CodexSession.cs](../../../src/Host/Providers/CodexSession.cs) · [ClaudeEvents.cs](../../../src/Host/Providers/ClaudeEvents.cs) · [ConversationRecovery.cs](../../../src/Tcode/ConversationRecovery.cs)

Checks · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs) · [ClaudeEventTests.cs](../../../tests/Host/Providers/ClaudeEventTests.cs) · [TimelineNoticeTests.cs](../../../tests/UI/TimelineNoticeTests.cs)

### L28

**Live exercise** · Approvals are scoped by session and request and preserve native choices, cancel and feedback. Structured input carries keyed answers. Resolution records the deciding author.

Ran two simultaneous Claude Code AskUserQuestion calls on Linux, cancelled London, verified the original Rome choices and sent West. Repeated with concurrent Write requests, rejected a foreign ID, a stale answer and an unknown option. One cancellation and one denial left no file. Both histories attributed both decisions to East reader.

**Limits** · Second peer in the same process, local model responses. No physical tablet.

Implementation · [TurnCommands.cs](../../../src/Host/Sessions/TurnCommands.cs) · [SessionEvents.cs](../../../src/Host/Sessions/SessionEvents.cs) · [ConversationRequests.cs](../../../src/Tcode/ConversationRequests.cs)

Checks · [AgentLifecycleTests.cs](../../../tests/Host/Sessions/AgentLifecycleTests.cs) · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs) · [ConversationCallbackTests.cs](../../../tests/UI/ConversationCallbackTests.cs) · [ApprovalAttentionTests.cs](../../../tests/UI/ApprovalAttentionTests.cs)

### L29

**Live exercise** · Model and option changes distinguish selected and running settings. Applying settings can succeed live, be refused or require a deferred restart. Account transfer can continue a supported native session.

On Linux with Claude Code, changed effort during an answer. Confirmed low in the following request without a relaunch. Selecting a million-token window caused live application to decline. The host relaunched with the same session ID, emitted the 1M window and delivered once. In two isolated account directories, copied the native transcript and continued with its ID. Made the source transcript unavailable in another run. Verified one fresh ID, a single transcript handoff with the first prompt and no repeat on a third message.

**Limits** · Local endpoints and isolated account homes. The account transfer did not exercise a paid login.

Implementation · [SessionSelection.cs](../../../src/Host/Sessions/SessionSelection.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs) · [AccountFiles.cs](../../../src/Host/Providers/AccountFiles.cs) · [ProviderModule.cs](../../../src/Host/Providers/ProviderModule.cs) · [ClaudeSession.cs](../../../src/Host/Providers/ClaudeSession.cs)

Checks · [SessionSelectionTests.cs](../../../tests/Host/Sessions/SessionSelectionTests.cs) · [ProviderModuleTests.cs](../../../tests/Host/Providers/ProviderModuleTests.cs) · [ProfileTests.cs](../../../tests/Host/Providers/ProfileTests.cs) · [ClaudeEventTests.cs](../../../tests/Host/Providers/ClaudeEventTests.cs)

### L30

**Live exercise** · Switch confirmation survives restart and includes partial answers. The relay record preserves the handoff. Long transcripts preserve original intent and recent context with visible omissions.

On Linux with Claude Code streaming a sentence, queued a second message, switched to Codex, interrupted and reopened the profile with ApplicationHost. An unconfirmed send was refused. On confirmation the destination received the relay once and the queued message once in order. Repeated with 70k opening and 68k closing prompts. Fixed clipping which lost the latest constraint. Inspected the first destination request for both ends, the partial answer, the elision marker and the absence of the large middle turn.

**Limits** · Both CLIs used local streaming model endpoints.

Implementation · [SessionRelay.cs](../../../src/Host/Sessions/SessionRelay.cs) · [TurnInput.cs](../../../src/Host/Sessions/TurnInput.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs) · [SessionSelection.cs](../../../src/Host/Sessions/SessionSelection.cs)

Checks · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs) · [SessionSelectionTests.cs](../../../tests/Host/Sessions/SessionSelectionTests.cs)

### L31

**Live exercise** · Compaction and goals honour provider support and live versus idle changes. Plan updates, goal status and usage freshness survive projection, with stale context counts cleared after compaction.

On Linux set a Codex goal during a turn, changed its objective, paused and cleared it. Set and cleared a Claude Code goal while idle. Rejected busy compaction on both. On idle compaction saw Claude clear its old context count and Codex replace it with a new sample. Both reported fresh usage on the next turn. Added support for the current Claude Task tools. Created two tasks, renamed and completed one, restarted the CLI, updated the other and deleted the first. All six transitions matched the independently imported native log. Opened the plan from the card with both status spellings.

**Limits** · Local model endpoints. A Claude goal check used a scripted reply.

Implementation · [TurnCommands.cs](../../../src/Host/Sessions/TurnCommands.cs) · [SessionTimeline.cs](../../../src/Host/Sessions/SessionTimeline.cs) · [ClaudePlan.cs](../../../src/Host/Providers/ClaudePlan.cs) · [ClaudeHistory.cs](../../../src/Host/Import/ClaudeHistory.cs) · [ClaudeTasks.cs](../../../src/Host/Providers/ClaudeTasks.cs) · [CodexEvents.cs](../../../src/Host/Providers/CodexEvents.cs) · [ToolsRail.cs](../../../src/Tcode/ToolsRail.cs) · [ToolsChrome.cs](../../../src/Tcode/ToolsChrome.cs)

Checks · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs) · [ClaudePlanTests.cs](../../../tests/Host/Providers/ClaudePlanTests.cs) · [ActivityRailTests.cs](../../../tests/UI/ActivityRailTests.cs) · [HistoryImportTests.cs](../../../tests/Host/Import/HistoryImportTests.cs)

### L32

**Live exercise** · Rewind availability exposes provider-specific targets, scopes and blocked states. Preview and execution handle turn or steer checkpoints. Result routing returns prompt data to the requester and holds older queued work.

Linux, two peers and Claude Code. Authorized a real Write, rejected a stale checkpoint, previewed the one-file deletion and applied it together with the prompt cut. Only the requester received a refill. Waited past the due time, sent the replacement and observed the previously held prompt accepted second. Repeated mid-turn. The CLI reverted the file but rejected the conversation cut as stale. The host reported a partial result, retained history and sent neither peer a refill.

**Limits** · The first peer test found duplicate recipient delivery. Rechecked both after restricting the host event to the initiating connection. Local model endpoint.

Implementation · [SessionRewind.cs](../../../src/Host/Sessions/SessionRewind.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs) · [ClaudeSession.cs](../../../src/Host/Providers/ClaudeSession.cs) · [SessionTimeline.cs](../../../src/Host/Sessions/SessionTimeline.cs) · [ConversationRewind.cs](../../../src/Tcode/ConversationRewind.cs)

Checks · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs) · [SessionCommandTests.cs](../../../tests/Host/Sessions/SessionCommandTests.cs)

### L33

**Live exercise** · Undo and provider return use the checkpoint and originating native session. Cross-handoff rewind distinguishes the carried prompt from prior turns. The abandoned branch can reopen independently when available.

On Linux, changed a Codex turn after a live Claude Code handoff, undid the handoff and resumed the prior Claude conversation. Also cut at the last prior Claude prompt, continued and verified the SQLite profile cold. Sent a stale ID, undid a valid rewind, cut again and replaced the prompt with OpenCode and pi. Undo expired at the next send. Reopened the earlier pi branch twice, got one ID, continued independently on both.

**Limits** · Local response servers. Claude refused an older target as stale on another run. Checked the explicit conversation_changed refusal and retention of Codex with all five prompts.

Implementation · [SessionRewind.cs](../../../src/Host/Sessions/SessionRewind.cs) · [SessionForks.cs](../../../src/Host/Sessions/SessionForks.cs) · [SessionTimeline.cs](../../../src/Host/Sessions/SessionTimeline.cs) · [ClaudeSession.cs](../../../src/Host/Providers/ClaudeSession.cs) · [CodexSession.cs](../../../src/Host/Providers/CodexSession.cs) · [PiSession.cs](../../../src/Host/Providers/PiSession.cs) · [OpenCodeSession.cs](../../../src/Host/Providers/OpenCodeSession.cs)

Checks · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs) · [TimelineTests.cs](../../../tests/Host/Sessions/TimelineTests.cs)

### L34

**Live exercise** · Forking supports a thread tail or eligible turn. Fork ancestry survives a second fork before launch and respects earlier rewinds. The forked copy interrupts inherited background activity.

Linux with Claude Code, Codex, OpenCode and pi. Forked after the second of three turns, copied the unopened fork and sent different messages to both and the original. Checked three distinct cursors and the model requests. Both copies lacked the third original prompt, and the source saw neither alternative. Rejected a stale checkpoint. Forked while a real Claude background command was running. Only the copy marked it interrupted.

**Limits** · Local model HTTP. pi follows the upstream fork-at-turn capability, so its second copy names the last eligible inherited turn explicitly.

Implementation · [SessionForks.cs](../../../src/Host/Sessions/SessionForks.cs) · [SessionModule.cs](../../../src/Host/Sessions/SessionModule.cs) · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs) · [SessionTimeline.cs](../../../src/Host/Sessions/SessionTimeline.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs)

Checks · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs) · [ThreadManagementTests.cs](../../../tests/Host/Sessions/ThreadManagementTests.cs)

### L35

**Live exercise** · The timeline retains session and turn boundaries, actual model, warnings, refusals, unreadable rows and withheld record references. Item updates merge streamed answer, reasoning and command output with final snapshots.

Linux SQLite app host. Compared mounted stream records, full replay, snapshot and cold read for reused IDs, two-part reasoning, an answer, multiline command output completed on the next turn, served model, warning and interruption. 26 live records became 22 after coalescing with matching entries, durations and usage. Imported a separate five-turn Claude Code trace through the old log reader and reopened it.

**Limits** · Controlled event timings for the overlaps and late completion. Real Claude CLI capture with loopback replies for the imported run.

Implementation · [SessionTimeline.cs](../../../src/Host/Sessions/SessionTimeline.cs) · [HistoryModule.cs](../../../src/Host/History/HistoryModule.cs) · [ConversationTimeline.cs](../../../src/Tcode/ConversationTimeline.cs) · [Replica.cs](../../../src/Tcode/Replica.cs)

Checks · [TimelineTests.cs](../../../tests/Host/Sessions/TimelineTests.cs) · [TimelineProjectionTests.cs](../../../tests/UI/TimelineProjectionTests.cs) · [TimelineNoticeTests.cs](../../../tests/UI/TimelineNoticeTests.cs)

### L36

**Live exercise** · Timing tracks turn and tool activity. Turn snapshots include checkpoints, file changes, status and usage. Partial history retains the session's usage totals.

Overlapping operations in a Linux application profile occupied 60 ms of the measured timeline. Checked an exact edit snapshot and an interrupted next turn. Live and reopened counts were 200 + 401 = 601. In the long profile, the initial window started at row 716. Host status and full history returned the same context limit and 490 tokens for the 98 turns since rewind, following the original reset semantics.

**Limits** · Durations and token values are deterministic inputs. These are accounting checks, not measured inference costs.

Implementation · [SessionTimeline.cs](../../../src/Host/Sessions/SessionTimeline.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs) · [HistoryWindow.cs](../../../src/Host/History/HistoryWindow.cs) · [ConversationContext.cs](../../../src/Tcode/ConversationContext.cs)

Checks · [TimelineTests.cs](../../../tests/Host/Sessions/TimelineTests.cs) · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs)

### L37

**Live exercise** · History windows use absolute cursors, complete turn boundaries and byte limits. Cold loading reconciles arrivals and discards obsolete subscriptions. Rewinds affect page boundaries.

Linux application host, SQLite and two successive loopback connections. Reopened 160 turns with a rewind, loaded 21 earlier pages from a 1,122-row journal and compared all 318 visible messages. The withheld turn did not reappear. Reattached twice while appending 150 numbered records each time. First snapshot ended at 1,129 with 143 live events, next at 1,273 with 149. No gaps or repeats.

**Limits** · Local TCP transport with test numbers. Deferred snapshot cancellation and revocation covered separately by the client wire suite.

Implementation · [HistoryModule.cs](../../../src/Host/History/HistoryModule.cs) · [HistoryWindow.cs](../../../src/Host/History/HistoryWindow.cs) · [HostConnection.cs](../../../src/Host/Transport/HostConnection.cs) · [Replica.cs](../../../src/Tcode/Replica.cs) · [Conversation.cs](../../../src/Tcode/Conversation.cs)

Checks · [ClientWireTests.cs](../../../tests/Host/Protocol/ClientWireTests.cs) · [SessionIndexTests.cs](../../../tests/Host/Sessions/SessionIndexTests.cs) · [TimelineProjectionTests.cs](../../../tests/UI/TimelineProjectionTests.cs)

### L38

**Live exercise** · On-demand reads retrieve a record, original image, preview or complete item output from open or cold history. Oversize responses explain the transport limit. Command feeds update live terminal frames.

Linux host. From a cold profile fetched a 177,211-byte image and 2,392-byte thumbnail, rejected a ten-byte inline limit, read 25,263 UTF-8 bytes of original tool output and checked a live multiline command. A reply over 16 MiB returned message_too_large. The next request on that socket succeeded. Loaded record 61, withheld at 16,777,365 bytes, as a full original after a second restart.

**Limits** · Actual TCP and original record streams. Controlled output and a gallery image.

Implementation · [HistoryModule.cs](../../../src/Host/History/HistoryModule.cs) · [HistoryWindow.cs](../../../src/Host/History/HistoryWindow.cs) · [HostConnection.cs](../../../src/Host/Transport/HostConnection.cs) · [ConversationWithheld.cs](../../../src/Tcode/ConversationWithheld.cs)

Checks · [ProfileStoreTests.cs](../../../tests/Host/Storage/ProfileStoreTests.cs) · [IncompleteSessionTests.cs](../../../tests/Host/Storage/IncompleteSessionTests.cs) · [ClientWireTests.cs](../../../tests/Host/Protocol/ClientWireTests.cs) · [TimelineProjectionTests.cs](../../../tests/UI/TimelineProjectionTests.cs) · [ToolCardTests.cs](../../../tests/UI/ToolCardTests.cs)

### L39

**Live exercise** · Native subagent mirrors route nested events into read-only child timelines. Outstanding requests stay linked to the lead. Late items and termination retain the correct owner and turn.

Linux, real Claude Code with loopback model. Returned nested Agent calls, followed by a Write from the grandchild. Approved it only on the lead. Checked the file, parent IDs, native IDs, completion of both transcript tails after the main turn, and three different final answers 6, 5 and 4. Sending to either mirror failed with read_only_session.

**Limits** · The replies were scripted independently of any view. Mounted lead selection and late-entry projection also have dedicated checks.

Implementation · [NativeSubagents.cs](../../../src/Host/Sessions/NativeSubagents.cs) · [ClaudeChildren.cs](../../../src/Host/Providers/ClaudeChildren.cs) · [ClaudeTasks.cs](../../../src/Host/Providers/ClaudeTasks.cs) · [SessionEvents.cs](../../../src/Host/Sessions/SessionEvents.cs)

Checks · [AgentLifecycleTests.cs](../../../tests/Host/Sessions/AgentLifecycleTests.cs) · [ProjectTests.cs](../../../tests/Host/Sessions/ProjectTests.cs) · [AgentPanelTests.cs](../../../tests/UI/AgentPanelTests.cs)

### L40

**Live exercise** · Dispatched children run as distinct background threads. Delivery opens an expectation and can wake or steer a child. Child workspace and permissions follow provider capabilities.

Linux Control MCP over HTTP launched Claude Code twice. Delta ran Sonnet and Gamma ran Opus. Checked the directory, parent, low effort, manual approval mode and pending report expectation. Replayed the same start request and obtained the same ID. While both were working I steered Delta twice with one key. Its CLI recorded a single acceptance. Only Delta's following model request mentioned Geneva.

**Limits** · Local model responses. Worktree variations also use disposable real Git checkouts.

Implementation · [AgentThreads.cs](../../../src/Host/Sessions/AgentThreads.cs) · [ControlOperate.cs](../../../src/Host/Tools/Control/ControlOperate.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs)

Checks · [AgentLifecycleTests.cs](../../../tests/Host/Sessions/AgentLifecycleTests.cs) · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs) · [ControlLifecycleTests.cs](../../../tests/Host/Tools/ControlLifecycleTests.cs)

### L41

**Live exercise** · Child decisions route approvals and questions back to the lead. Approval policy offers auto, orchestrator, always allow and manual. Native option IDs and the space policy govern what can be answered.

On Linux exercised manual, orchestrator, auto and always allow with Claude Code. Checked both declined writes and two completed writes. Rejected an unrelated lead, invalid option, attempt to answer for the user and duplicate responses. A single saved decision appeared on the child and lead. Answered a real AskUserQuestion via MCP. Paired an iroh client on loopback. A restricted space refused Opus and still waited for a decision on a Sonnet child write after switching to always allow. Denying it from that client left no file.

**Limits** · Locally scripted model. Named nonstandard native option and custom labels have separate protocol fixtures.

Implementation · [AgentThreads.cs](../../../src/Host/Sessions/AgentThreads.cs) · [AgentReports.cs](../../../src/Host/Sessions/AgentReports.cs) · [ControlRespond.cs](../../../src/Host/Tools/Control/ControlRespond.cs) · [SpacePolicy.cs](../../../src/Host/Remote/SpacePolicy.cs) · [RemoteAccess.cs](../../../src/Host/Remote/RemoteAccess.cs)

Checks · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs) · [AgentLifecycleTests.cs](../../../tests/Host/Sessions/AgentLifecycleTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs) · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs)

### L42

**Live exercise** · Result settlement delivers an explicit report at turn end, supports replacements, reminder, labelled fallback and failure. Pending delivery survives a lead restart. Unrelated background wakes do not count as reports.

On Linux a Claude Code Sonnet child called report_result over Tcode MCP. A silent Opus child got one reminder, then a labeled fallback. Both stayed queued across a SQLite restart, with child IDs and titles, until the lead took delivery once. Additional live requests replaced an early report, corrected it next turn and surfaced an HTTP 400 as failure.

**Limits** · Local model endpoint supplied deterministic responses.

Implementation · [AgentReports.cs](../../../src/Host/Sessions/AgentReports.cs) · [AgentThreads.cs](../../../src/Host/Sessions/AgentThreads.cs) · [ControlRespond.cs](../../../src/Host/Tools/Control/ControlRespond.cs) · [SessionTimeline.cs](../../../src/Host/Sessions/SessionTimeline.cs)

Checks · [AgentLifecycleTests.cs](../../../tests/Host/Sessions/AgentLifecycleTests.cs) · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs)

### L43

**Live exercise** · Cancel and settle children distinguish cancelled work from completed results. Lead activity stays open for unsettled children. Bulk settlement skips running children.

Linux, two real Claude Code child sessions started via Control MCP. Kept one request in flight, let the sibling finish both turns, and confirmed settle_children returned only the finished ID as settled and the active ID as skipped. Cancelled the active child and checked that it closed, lost its expectation and added no report. The finished sibling's pending result remained on the lead.

**Limits** · Local model service. Cancellation confirmation also exercised in mounted Fuju UI.

Implementation · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs) · [AgentReports.cs](../../../src/Host/Sessions/AgentReports.cs) · [AgentPanel.cs](../../../src/Tcode/AgentPanel.cs)

Checks · [AgentLifecycleTests.cs](../../../tests/Host/Sessions/AgentLifecycleTests.cs) · [AgentPanelTests.cs](../../../tests/UI/AgentPanelTests.cs) · [ControlLifecycleTests.cs](../../../tests/Host/Tools/ControlLifecycleTests.cs)

### L44

**Live exercise** · Selecting a collaboration switches to its decision model. The brief uses member accounts, allowed efforts, mandates and saved model guides when Control and the instruction channel are available.

On Linux, activated an Opus lead and a Sonnet contributor with separate Claude Code profiles. Checked the actual model request and child transcript for title, duties, account, guide and low effort. A mismatched profile and an out-of-policy high effort request were rejected.

**Limits** · Local model endpoint.

Implementation · [Collaborations.cs](../../../src/Host/Sessions/Collaborations.cs) · [AgentThreads.cs](../../../src/Host/Sessions/AgentThreads.cs) · [ControlSettings.cs](../../../src/Host/Tools/Control/ControlSettings.cs) · [HostSettings.cs](../../../src/Host/Preferences/HostSettings.cs)

Checks · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs)

### L45

**Live exercise** · Model research opens a dedicated scratch thread for a Control-capable lead. Template updates validate and cache newer definitions. Bundled templates have a supported version and lead mandate.

On Linux the decision Claude Code CLI saved a profile-specific guide via Tcode MCP in the daily scratch thread. Checked the next brief and reopened it. Control off returned collaboration_needs_control. Rebuilt with the October 20 template fixture, fetched the November 21 revision from upstream, refreshed twice and recovered the cache on offline restart.

**Limits** · Approved the guide manually because the local model endpoint does not provide Claude's server-side auto review.

Implementation · [Collaborations.cs](../../../src/Host/Sessions/Collaborations.cs) · [ControlSettings.cs](../../../src/Host/Tools/Control/ControlSettings.cs) · [HostSettings.cs](../../../src/Host/Preferences/HostSettings.cs)

Checks · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs)

### L46

**Live exercise** · Host data defaults to `~/.tcode` with a `TCODE_DATA_DIR` override. Store ownership rejects a second writer and permits relaunch to wait. Older data roots move only when appropriate.

On Linux opened the same disposable host profile twice. The second writer failed and a clean relaunch succeeded. The populated current root won over a competing old one. Interrupted a 2 MiB relocation by killing the process and verified the resumed copy by digest.

Implementation · [ProfileStore.cs](../../../src/Host/Storage/ProfileStore.cs) · [ProfilePaths.cs](../../../src/Host/Storage/ProfilePaths.cs) · [ProfileRelocation.cs](../../../src/Host/Storage/ProfileRelocation.cs)

Checks · [ProfileStoreTests.cs](../../../tests/Host/Storage/ProfileStoreTests.cs) · [ProfileRelocationTests.cs](../../../tests/Host/Storage/ProfileRelocationTests.cs)

### L47

**Live exercise** · Legacy migration stages the index, logs and progress before publishing and archiving. Older arrays, cancellation and restart preserve source data and refuse invalid or newer databases.

Killed real Linux processes separately during import and publication of 60 events recorded from Claude Code plus a malformed line. Verified no partial profile published, matching IDs, creation and edit times, all event clocks and unchanged source digests across two restarts. A broken index remained untouched.

**Limits** · The C# host keeps the original index and logs in place as the archive. It publishes the managed data in one transaction.

Implementation · [LegacyReader.cs](../../../src/Host/Storage/LegacyReader.cs) · [LegacyCodec.cs](../../../src/Host/Storage/LegacyCodec.cs) · [ProfileStore.cs](../../../src/Host/Storage/ProfileStore.cs) · [ProfileRelocation.cs](../../../src/Host/Storage/ProfileRelocation.cs)

Checks · [ProfileStoreTests.cs](../../../tests/Host/Storage/ProfileStoreTests.cs) · [ProfileRelocationTests.cs](../../../tests/Host/Storage/ProfileRelocationTests.cs) · [IncompleteSessionTests.cs](../../../tests/Host/Storage/IncompleteSessionTests.cs)

### L48

**Live exercise** · Released database formats include old event positions and current keyed rows. The event codec references SHA-256 blobs and decodes Zstandard rows with optional dictionaries. Background upgrades coexist with new writes.

On Linux the released host wrote v3 metadata, Zstandard events, an 8,960-byte image and a Japanese/Chinese draft. Imported real copies plus a mixed v1/v3 copy with a stale overlapping row. With 665 MB free, saw 5 rows waiting and appended a complete turn. Compared all 16,143 JSONL bytes including 8 events and the image before and after restart, after resuming on a larger volume, and on a final restart without the old database. Source database and image hashes were unchanged.

**Limits** · Startup reads legacy events before the background copy begins. Originals are needed until the copy finishes. Missing images can be restored later.

Implementation · [LegacyReader.cs](../../../src/Host/Storage/LegacyReader.cs) · [LegacyCodec.cs](../../../src/Host/Storage/LegacyCodec.cs) · [ProfileStore.cs](../../../src/Host/Storage/ProfileStore.cs) · [HistoryMigration.cs](../../../src/Host/Storage/HistoryMigration.cs) · [ThreadExport.cs](../../../src/Host/History/ThreadExport.cs)

Checks · [ProfileStoreTests.cs](../../../tests/Host/Storage/ProfileStoreTests.cs)

### L49

**Live exercise** · Ordered persistence batches deltas and flushes at shutdown. Compaction removes superseded diffs and repeated deltas. Turn indexes survive imports and forks. Unreadable threads retain their rows.

Terminated a Linux process during a 9,500-fragment write. SQLite integrity passed. Two reopens retained the 75 committed answers, 3,225 positions, 3,000 emptied redundant fragments and 25 aligned pages. Removed one row, damaged its neighbor, appended another event and verified later messages and the original broken bytes. Repeated socket replay with two clients and 150 records per reconnect.

**Limits** · Deterministic host writer. The uncommitted batch was rolled back. No claim of recovery from a damaged SQLite file header.

Implementation · [ProfileStore.cs](../../../src/Host/Storage/ProfileStore.cs) · [EventLog.cs](../../../src/Host/Storage/EventLog.cs) · [SessionTimeline.cs](../../../src/Host/Sessions/SessionTimeline.cs) · [SessionModule.cs](../../../src/Host/Sessions/SessionModule.cs) · [HistoryWindow.cs](../../../src/Host/History/HistoryWindow.cs)

Checks · [ProfileStoreTests.cs](../../../tests/Host/Storage/ProfileStoreTests.cs)

### L50

**Live exercise** · Settings migration carries forward historic configuration and profile secrets stay separate. Unknown keys, option selections and legacy thread metadata must survive updates.

Linux upgrade from settings.json. Verified the nested Claude Code path, seed copy, inherited binary after editing the harness, preserved permission mode, unknown settings and old provider session ID. Updated one disposable profile's secret, confirmed mode 0600 and checked the other profile's value remained unchanged without logging either.

**Limits** · Generated local account data.

Implementation · [HostSettings.cs](../../../src/Host/Preferences/HostSettings.cs) · [LegacyReader.cs](../../../src/Host/Storage/LegacyReader.cs) · [Harness.cs](../../../src/Host/Providers/Harness.cs) · [HarnessProfiles.cs](../../../src/Host/Providers/HarnessProfiles.cs) · [HostServices.cs](../../../src/Host/HostServices.cs)

Checks · [ProfileTests.cs](../../../tests/Host/Providers/ProfileTests.cs) · [ProfileStoreTests.cs](../../../tests/Host/Storage/ProfileStoreTests.cs)

### L51

**Live exercise** · Disk usage separates conversations, images, worktrees, other data and account state. Measurement reports progress using the configured native profile locations.

On Linux queried disk_usage before and after adding an attachment, preview and detached Git worktree. Compared against du for Claude Code profiles sharing a config through a symlink, nested Cursor config and data directories with a hard link, OpenCode and Antigravity. Account totals and categories matched allocated bytes.

**Limits** · Windows reports logical file sizes. Only Linux allocations were checked against du.

Implementation · [PreferencesModule.cs](../../../src/Host/Preferences/PreferencesModule.cs) · [UsageDirectory.cs](../../../src/Host/Preferences/UsageDirectory.cs) · [Harness.cs](../../../src/Host/Providers/Harness.cs)

Checks · [DiskUsageTests.cs](../../../tests/Host/Preferences/DiskUsageTests.cs)

### L52

**Live exercise** · External discovery follows each account's Claude projects, desktop metadata and Codex current and archived sessions. Importer selection covers Claude Code, Desktop, Agent SDK, T3 Code and Codex CLI or Desktop with resumable IDs.

Started the Claude Code 2.1.346 CLI in print mode and Codex CLI 0.172.0-alpha.2 in exec mode outside Tcode on Linux. Imported both using separate profiles through a normal project, reopened the host and sent another turn on each. Both wrote to the original native transcript file. The scan labeled Claude print as Agent SDK (sdk-cli) and Codex as CLI.

**Limits** · Model replies came from the local endpoint. Desktop and T3 source labels used copied metadata, with the macOS Claude Desktop metadata lookup covered by fixtures.

Implementation · [ExternalHistory.cs](../../../src/Host/Import/ExternalHistory.cs) · [ExternalImportModule.cs](../../../src/Host/Import/ExternalImportModule.cs) · [Transcript.cs](../../../src/Host/Import/Transcript.cs)

Checks · [HistoryImportTests.cs](../../../tests/Host/Import/HistoryImportTests.cs)

### L53

**Live exercise** · Codex rollouts retain compression support, inherited forks and rollback boundaries. Claude transcripts select the surviving branch. Progress and errors distinguish imported, duplicate or empty, and failed files.

Added real Linux Codex parent and fork rollouts to archived_sessions with external origin metadata and Zstandard compression, plus an explicit rollback. Replayed Claude Code with an explicit selected leaf and a plan with TaskUpdate. Verified inherited messages, absent discarded ones, plan and tool records. Corrupted a scanned file before importing. First pass imported six and failed one, second skipped six and failed one. The scan separately listed an initially damaged file.

**Limits** · Controlled edits on copies of native logs. Live continuation on both unchanged external CLI originals is covered by L52.

Implementation · [ExternalHistory.cs](../../../src/Host/Import/ExternalHistory.cs) · [ClaudeHistory.cs](../../../src/Host/Import/ClaudeHistory.cs) · [CodexHistory.cs](../../../src/Host/Import/CodexHistory.cs) · [CodexRollouts.cs](../../../src/Host/Import/CodexRollouts.cs) · [Transcript.cs](../../../src/Host/Import/Transcript.cs) · [ExternalImportModule.cs](../../../src/Host/Import/ExternalImportModule.cs)

Checks · [HistoryImportTests.cs](../../../tests/Host/Import/HistoryImportTests.cs)

### L54

**Live exercise** · Content search filters threads and entry kinds, counts per turn and pages snippets. Index refresh uses final visible content after updates and removals. Activity backfill recovers missing projections.

On Linux searched an imported Claude Code task transcript and live records. Recovered activity time from raw events. A real iroh space device saw five of the six local hits. Control MCP over HTTP returned two tool hits in two turns and two pages. Read the first anchor. Rewind, append and deletion changed the visible count from five to three to four to zero.

Implementation · [SessionSearch.cs](../../../src/Host/History/SessionSearch.cs) · [SearchableEntry.cs](../../../src/Host/History/SearchableEntry.cs) · [ControlSearch.cs](../../../src/Host/Tools/Control/ControlSearch.cs) · [SessionModule.cs](../../../src/Host/Sessions/SessionModule.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs)

Checks · [SessionSearchTests.cs](../../../tests/Host/Sessions/SessionSearchTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs) · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs)

### L55

**Live exercise** · Thread export flushes the store and returns a suggested filename and MIME type within the transfer limit. Markdown and versioned JSONL reference local attachments and disclose the lack of automatic redaction.

On Linux exported an active 300-command conversation. Verified MIME, filenames, the versioned JSONL header, all 317 ordered records, local attachment reference, Markdown output fences and the final incomplete turn. Both formats refused a payload over 8 MiB. A real SQLite trigger blocked a commit, the export reported store_flush_failed and worked after the constraint was lifted.

**Limits** · The long conversation used deterministic host events.

Implementation · [HistoryModule.cs](../../../src/Host/History/HistoryModule.cs) · [ThreadExport.cs](../../../src/Host/History/ThreadExport.cs) · [WorkspaceActions.cs](../../../src/Tcode/WorkspaceActions.cs)

Checks · [ProfileStoreTests.cs](../../../tests/Host/Storage/ProfileStoreTests.cs) · [ThreadExportTests.cs](../../../tests/UI/ThreadExportTests.cs)

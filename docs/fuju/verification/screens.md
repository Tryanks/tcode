# Clients and settings

[Original behavior and acceptance steps](../screens-map.md) · [Environments and status definitions](README.md) · [Gallery](../../fuju-comparison/README.md)

### U01

**Live exercise** · Restore the host, thread and panel across restarts, dropping transient routes. Unsent work can take precedence. A receipt alone does not open a thread.

On Linux launched a local workspace with a pending rename, then a read receipt alone. Saw the renamed thread first and the latest thread for a receipt. Interrupted a rename with the outbox locked. Quit waited for the disk write without a network reply in ten independent runs. Reopened a plan on active and settled threads at 390 and 1200 px. Deleted, malformed and foreign routes returned to the list.

**Limits** · Phone geometry used the shared Fuju shell on Linux.

Implementation · [Machines.cs](../../../src/Tcode/Machines.cs) · [WorkspaceStartup.cs](../../../src/Tcode/WorkspaceStartup.cs) · [DeviceNavigation.cs](../../../src/Tcode/DeviceNavigation.cs) · [ConnectionDelivery.cs](../../../src/Tcode/ConnectionDelivery.cs) · [WorkspaceActions.cs](../../../src/Tcode/WorkspaceActions.cs) · [ToolsDock.cs](../../../src/Tcode/ToolsDock.cs)

Checks · [StartupNavigationTests.cs](../../../tests/UI/StartupNavigationTests.cs) · [CompactComposerLayoutTests.cs](../../../tests/UI/CompactComposerLayoutTests.cs) · [MachineConnectionTests.cs](../../../tests/UI/MachineConnectionTests.cs)

### U02

**Live exercise** · Machines, groups and spaces open in the selected scope. Side-by-side hosts keep commands and read-only state separate. Re-pair or retry after rejection or local startup failure.

Linux desktop with two live iroh hosts in an actual machine group. Both had review. Dragged Laptop beside Studio, typed distinct drafts, narrowed and restored the window, took Studio offline and saved a note through Laptop. Paired Studio again, sent different notes through the two panes and read them back on their owners. Zoomed, restored, closed one. Also revoked and restored a parked workspace and opened a saved machine before its picker.

**Limits** · Loopback and mounted Fuju windows. Host membership and a space remain separate scopes.

Implementation · [Machines.cs](../../../src/Tcode/Machines.cs) · [GroupPanes.cs](../../../src/Tcode/GroupPanes.cs) · [PaneDrop.cs](../../../src/Tcode/PaneDrop.cs) · [MachineConnection.cs](../../../src/Tcode/MachineConnection.cs) · [WorkspaceConnection.cs](../../../src/Tcode/WorkspaceConnection.cs) · [Replica.cs](../../../src/Tcode/Replica.cs)

Checks · [MachineConnectionTests.cs](../../../tests/UI/MachineConnectionTests.cs) · [GroupPaneTests.cs](../../../tests/UI/GroupPaneTests.cs) · [GroupThreadOrderTests.cs](../../../tests/UI/GroupThreadOrderTests.cs) · [MobileLifecycleTests.cs](../../../tests/UI/MobileLifecycleTests.cs) · [SettingsAccessTests.cs](../../../tests/UI/SettingsAccessTests.cs)

### U03

**Live exercise** · Pane controls split right or down, focus, swap, move a thread, zoom, close one or others and choose single, columns, one beside two, grid or spread agents. Placement supports drop beside or replace.

Linux Fuju desktop. Dropped into the center and four edges, checked a duplicate and narrow split, swapped North and South with distinct drafts, focused in both directions, zoomed and pressed Tab 100 times. Moved North, closed the other pane, split down, closed one pane and cycled grid, one beside two, columns and single. Reopened South with its draft. In both themes the lead stayed left with the newest five active children, one overflow and two ineligible siblings excluded.

**Limits** · The five-child ordering was exercised separately when capturing the spread view. See the PR record for the deleted intermittent test.

Implementation · [Panes.cs](../../../src/Tcode/Panes.cs) · [PaneDrop.cs](../../../src/Tcode/PaneDrop.cs) · [PanesNavigation.cs](../../../src/Tcode/PanesNavigation.cs) · [ChatHeader.cs](../../../src/Tcode/ChatHeader.cs) · [GroupPanes.cs](../../../src/Tcode/GroupPanes.cs) · [WindowMenuAnchor.cs](../../../src/Tcode/WindowMenuAnchor.cs)

Checks · [PaneDropTests.cs](../../../tests/UI/PaneDropTests.cs) · [GroupPaneTests.cs](../../../tests/UI/GroupPaneTests.cs) · [PaneGeometryTests.cs](../../../tests/UI/PaneGeometryTests.cs) · [PaneSubscriptionsTests.cs](../../../tests/UI/PaneSubscriptionsTests.cs)

### U04

**Live exercise** · Each pane's drawer shares the last width. Plan, terminal, diff, agents, PRs and preview dock or cover depending on space. Keyboard ownership follows the mode.

Linux desktop with a PTY and a local Git repository. Opened changes and plan in different panes, dragged 560 to 568 px, zoomed, narrowed to 1060, pressed Escape on the right and typed in that composer. The left stayed open. Restored both through 460 and 2100 px, swapped the panes and checked the drawers followed their threads. Reopened a split diff with wrap off and the other thread with defaults.

**Limits** · See the narrow and wide captures under Additional views.

Implementation · [ToolsDock.cs](../../../src/Tcode/ToolsDock.cs) · [ToolsChrome.cs](../../../src/Tcode/ToolsChrome.cs) · [Panes.cs](../../../src/Tcode/Panes.cs) · [ChatHeader.cs](../../../src/Tcode/ChatHeader.cs) · [CompactBack.cs](../../../src/Tcode/CompactBack.cs)

Checks · [ToolDockTests.cs](../../../tests/UI/ToolDockTests.cs) · [TerminalDockIntegrationTests.cs](../../../tests/UI/TerminalDockIntegrationTests.cs) · [DiffReviewTests.cs](../../../tests/UI/DiffReviewTests.cs) · [AgentPanelTests.cs](../../../tests/UI/AgentPanelTests.cs)

### U05

**Live exercise** · Wide sidebar and settings rail adapt to compact routes. Tablet resizing preserves thread, draft, connection and split width. Back dismisses the keyboard, sheet or viewer before leaving its page.

Resized the Linux desktop to 390 px, typed, toggled and dismissed the overlaid list, selected a different thread and returned to the first draft at full width. Changed widths with two docked panels. On the compact Linux layout exercised nested agents, return to the lead's reading position, the on-screen keyboard path, settings and terminal back handling.

**Limits** · Window and compact viewport changes. No physical tablet rotation.

Implementation · [Workspace.cs](../../../src/Tcode/Workspace.cs) · [Sidebar.cs](../../../src/Tcode/Sidebar.cs) · [WorkspaceStartup.cs](../../../src/Tcode/WorkspaceStartup.cs) · [SettingsLayout.cs](../../../src/Tcode/SettingsLayout.cs) · [CompactBack.cs](../../../src/Tcode/CompactBack.cs) · [CompactAgentNavigation.cs](../../../src/Tcode/CompactAgentNavigation.cs)

Checks · [SidebarIntegrationTests.cs](../../../tests/UI/SidebarIntegrationTests.cs) · [CompactNavigationTests.cs](../../../tests/UI/CompactNavigationTests.cs) · [CompactAgentNavigationTests.cs](../../../tests/UI/CompactAgentNavigationTests.cs) · [CompactComposerLayoutTests.cs](../../../tests/UI/CompactComposerLayoutTests.cs) · [MobileLifecycleTests.cs](../../../tests/UI/MobileLifecycleTests.cs)

### U06

**Live exercise** · Platform shortcuts select visible rows 1–9, cycle with Ctrl+Tab and reverse, undo thread actions, edit and copy diffs. Model picker, focused editor and terminal retain their own keys. Palette uses the platform modifier with K.

Linux desktop. Navigated visible rows with number keys, Ctrl+Tab and reverse order, checked a folded project and exercised separate text and unpin undo. Repeated Ctrl+2, Ctrl+Tab and Ctrl+K with model search and a PTY focused. Neither ceded its input to the workspace. Typed an echo command and read its file back. Copied selected removed lines from a diff.

**Limits** · Linux keyboard modifiers here. See the platform runs for other OS coverage.

Implementation · [WorkspaceActions.cs](../../../src/Tcode/WorkspaceActions.cs) · [ConversationModels.cs](../../../src/Tcode/ConversationModels.cs) · [ToolsTerminalViewport.cs](../../../src/Tcode/ToolsTerminalViewport.cs) · [ToolsDiffSelection.cs](../../../src/Tcode/ToolsDiffSelection.cs)

Checks · [ThreadUndoTests.cs](../../../tests/UI/ThreadUndoTests.cs) · [DiffReviewTests.cs](../../../tests/UI/DiffReviewTests.cs) · [TerminalDockIntegrationTests.cs](../../../tests/UI/TerminalDockIntegrationTests.cs)

### U07

**Live exercise** · Palette actions include new thread, quick chat, settings, theme, panes, tools, updates, merge worktree and export. Message search queries all attached hosts, rejects stale replies and opens a result at its turn. More hits page per host.

Searched two paired Linux hosts with 1 and 53 matches. Loaded the second page from only one host and opened the 53rd result there. Blocked the older query and checked replacement and dismissal. Ran theme, settings, Escape, diff, PTY, split right and quick thread from the palette. Fixed losing the split action on dismissal. Typed into the new pane and read the resulting draft from Notes.

**Limits** · Update, merge and export have separate execution checks. Here I inspected availability of those commands.

Implementation · [PaletteView.cs](../../../src/Tcode/PaletteView.cs) · [PaletteCommands.cs](../../../src/Tcode/PaletteCommands.cs) · [WorkspaceActions.cs](../../../src/Tcode/WorkspaceActions.cs) · [SettingsLayout.cs](../../../src/Tcode/SettingsLayout.cs) · [Panes.cs](../../../src/Tcode/Panes.cs)

Checks · [CommandPaletteTests.cs](../../../tests/UI/CommandPaletteTests.cs) · [DraftProjectPaletteTests.cs](../../../tests/UI/DraftProjectPaletteTests.cs) · [ThreadExportTests.cs](../../../tests/UI/ThreadExportTests.cs) · [GroupPaneTests.cs](../../../tests/UI/GroupPaneTests.cs)

### U08

**Live exercise** · New thread offers a project picker, permitted project creation and recent threads. Project selection reuses a standing draft and respects mobile focus and fallback.

On a Linux desktop selected Beta from Alpha by typing Bdoc. Started a quick draft, typed and immediately switched to North, launched another quick chat and reopened the first draft. Changed it and quit immediately. Reopened the same profile, checked both the composer and SQLite and confirmed the delivery queue drained. Tested unavailable targets, pending actions and date changes in L02 and L06.

**Limits** · Mobile focus used the compact layout. No hardware phone keyboard.

Implementation · [Sidebar.cs](../../../src/Tcode/Sidebar.cs) · [ProjectChooser.cs](../../../src/Tcode/ProjectChooser.cs) · [WorkspaceStartup.cs](../../../src/Tcode/WorkspaceStartup.cs) · [PaletteCommands.cs](../../../src/Tcode/PaletteCommands.cs) · [Conversation.cs](../../../src/Tcode/Conversation.cs) · [MessageDraft.cs](../../../src/Tcode/MessageDraft.cs) · [WorkspaceActions.cs](../../../src/Tcode/WorkspaceActions.cs)

Checks · [DraftProjectPaletteTests.cs](../../../tests/UI/DraftProjectPaletteTests.cs) · [StartupNavigationTests.cs](../../../tests/UI/StartupNavigationTests.cs) · [MessageDraftTests.cs](../../../tests/UI/MessageDraftTests.cs) · [ThreadUndoTests.cs](../../../tests/UI/ThreadUndoTests.cs)

### U09

**Live exercise** · Host folder completion handles keyboard selection, recent roots, new folders and existing projects. Import progress reports tool, skipped items and individual failures.

Completed paths using Tab, opened an existing folder, created a new one, then selected a recent root with actual Claude Code and Codex CLI histories on Linux. Saw both progress updates, two imports, a skipped empty history and the individual path and error for a file changed after scanning. Closed the result and read both two-turn conversations in full. Repeated the selection and result flow at 376 × 812 from the compact thread list. Verified a new starting directory arrived while the picker was still open.

**Limits** · Agent sessions used the local model endpoint. The stale file was changed deliberately between scan and import.

Implementation · [ProjectChooser.cs](../../../src/Tcode/ProjectChooser.cs) · [ProjectChooserView.cs](../../../src/Tcode/ProjectChooserView.cs) · [ProjectImport.cs](../../../src/Tcode/ProjectImport.cs) · [ExternalImportModule.cs](../../../src/Host/Import/ExternalImportModule.cs)

Checks · [ProjectPickerTests.cs](../../../tests/UI/ProjectPickerTests.cs) · [HistoryImportTests.cs](../../../tests/Host/Import/HistoryImportTests.cs) · [SidebarIntegrationTests.cs](../../../tests/UI/SidebarIntegrationTests.cs)

### U10

**Live exercise** · Project actions support reveal, rules, sort, filtering, moving, archiving and removal. Missing roots offer repair or removal. Artwork browses host paths. Sharing targets that machine's space.

On Linux browsed and moved an actual folder, repaired a missing root during a Claude Code turn, checked project artwork replacement and reset (L03), sorting, membership of two distinct spaces, unsharing, and a real iroh project handoff from the sidebar. Archived threads and removed a separate disposable project (L15–16).

**Limits** · The file manager integration depends on the local desktop. See R20 and R46 for the separate hosting and transfer runs.

Implementation · [SidebarProjectActions.cs](../../../src/Tcode/SidebarProjectActions.cs) · [ProjectRootDialog.cs](../../../src/Tcode/ProjectRootDialog.cs) · [ProjectIconPicker.cs](../../../src/Tcode/ProjectIconPicker.cs) · [ProjectMoveDialog.cs](../../../src/Tcode/ProjectMoveDialog.cs) · [SettingsProjects.cs](../../../src/Tcode/SettingsProjects.cs)

Checks · [ProjectPickerTests.cs](../../../tests/UI/ProjectPickerTests.cs) · [ProjectIconPickerTests.cs](../../../tests/UI/ProjectIconPickerTests.cs) · [ProjectMoveTests.cs](../../../tests/UI/ProjectMoveTests.cs) · [SharedProjectVisibilityTests.cs](../../../tests/UI/SharedProjectVisibilityTests.cs) · [HostingFormsTests.cs](../../../tests/UI/HostingFormsTests.cs)

### U11

**Live exercise** · Recent and grouped lists preserve layout. Settled shelves page independently by project and preserve scroll. Status rows identify work, background activity and the waiting agent.

On Linux opened two project shelves holding 61 and 38 old conversations with five IDs per timestamp. Paged through all 99 in order. At an 11 px inset renamed one from the host, switched to Recents and back and measured the same Y. On a 393 px compact client held an actual Claude Code 2.1.346 request open beside an unread thread and a scheduled message, then let the turn finish. Observed Working clear and Waiting persist. Replayed nested approvals, questions and background counts at 320 and 393 px in en, ja and zh-CN.

**Limits** · Child and task badges used controlled host updates. The compact layout ran on Linux.

Implementation · [Sidebar.cs](../../../src/Tcode/Sidebar.cs) · [SidebarChrome.cs](../../../src/Tcode/SidebarChrome.cs) · [SidebarThreadRow.cs](../../../src/Tcode/SidebarThreadRow.cs) · [ThreadBrowser.cs](../../../src/Tcode/ThreadBrowser.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs)

Checks · [SidebarIntegrationTests.cs](../../../tests/UI/SidebarIntegrationTests.cs) · [CompactAgentNavigationTests.cs](../../../tests/UI/CompactAgentNavigationTests.cs) · [GroupThreadOrderTests.cs](../../../tests/UI/GroupThreadOrderTests.cs)

### U12

**Live exercise** · Arrange supports pin, unpin, settle and reopen. Dragging and undo preserve order. Phone swipes respect view-only, rename, draft and busy states.

Opened Arrange without first loading the settled list. Expanded 10 and fetched 4 more. Dragged the first settled thread to pinned, unpinned it, moved an active thread to settled and undid that move. Swiped live Claude Code work and scheduled work. Neither moved. Checked short, reversed and committed swipes, draft protection and reopening. Sent two touch drags across a change to read-only, with zero settlement commands. Reopened both paired pin owners on disk in L12.

**Limits** · The read-only transition came from a controlled host. Touch input used the compact Linux window.

Implementation · [ArrangeThreads.cs](../../../src/Tcode/ArrangeThreads.cs) · [CompactThreadSwipe.cs](../../../src/Tcode/CompactThreadSwipe.cs) · [ThreadBrowser.cs](../../../src/Tcode/ThreadBrowser.cs) · [ThreadUndo.cs](../../../src/Tcode/ThreadUndo.cs)

Checks · [ThreadUndoTests.cs](../../../tests/UI/ThreadUndoTests.cs) · [SidebarIntegrationTests.cs](../../../tests/UI/SidebarIntegrationTests.cs) · [GroupThreadOrderTests.cs](../../../tests/UI/GroupThreadOrderTests.cs)

### U13

**Live exercise** · Thread menus rename, generate or stop a title, mark unread, fork, merge, move, link a PR, adjust follow-up or auto-settle, park, stop watches, archive, delete and copy path or ID. Undo tracks reversible actions.

On the Linux compact client opened a real Claude Code conversation, started a new title, cancelled it, copied the exact thread ID and checkout path and marked unread. Waited for the list to reorder and obtained a replacement title on the second generation. On desktop cancelled an inline edit, split North and South, archived North and invoked Undo from the other side. Both titles returned to their original panes. Also checked directed moves, follow-up, park and settlement, checkout deletion, forks and watches in the host exercises.

**Limits** · The menu flow used a local model endpoint. Host-level exercises do not cover every menu combination.

Implementation · [CompactThreadActions.cs](../../../src/Tcode/CompactThreadActions.cs) · [CompactThreadMenu.cs](../../../src/Tcode/CompactThreadMenu.cs) · [ThreadManagement.cs](../../../src/Tcode/ThreadManagement.cs) · [ThreadUndo.cs](../../../src/Tcode/ThreadUndo.cs) · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs)

Checks · [SidebarIntegrationTests.cs](../../../tests/UI/SidebarIntegrationTests.cs) · [ThreadUndoTests.cs](../../../tests/UI/ThreadUndoTests.cs) · [ThreadDeletionTests.cs](../../../tests/UI/ThreadDeletionTests.cs) · [ThreadManagementTests.cs](../../../tests/Host/Sessions/ThreadManagementTests.cs)

### U14

**Live exercise** · Markdown or JSONL exports use the host artifact. Delivery shows size and name and offers copy, device download or disk save where supported.

Paired two Linux iroh hosts with the same review ID and selected the Laptop thread. Its Markdown (504 bytes) and JSONL (629 bytes) matched the remote artifacts in the chooser output and clipboard. Cancelling left both unchanged. Also exported a different thread through authenticated Chromium over HTTPS. The browser downloaded 660 and 1,038 bytes and each hash matched its clipboard text.

**Limits** · The native chooser was driven through Fuju's test platform. The browser used Chromium on Linux.

Implementation · [WorkspaceActions.cs](../../../src/Tcode/WorkspaceActions.cs) · [BrowserDownloads.cs](../../../src/BrowserPlatform/BrowserDownloads.cs) · [ThreadExport.cs](../../../src/Host/History/ThreadExport.cs) · [HistoryModule.cs](../../../src/Host/History/HistoryModule.cs)

Checks · [ThreadExportTests.cs](../../../tests/UI/ThreadExportTests.cs) · [BrowserTests.cs](../../../tests/Published/BrowserTests.cs)

### U15

**Live exercise** · Shared draft edits protect active IME composition and dictation. Destination switches, rewind prefill and edit history preserve local typing. Tapping in the marked text repositions the caret without ending composition.

Paired a Linux Fuju window and a second client to the same host over iroh. Wrote 時刻表, started きょうと, observed 遠隔地からの更新 arrive during composition and kept the marked text. Committed 京都, undid and redid the edit against the host, typed 発 and switched threads immediately. A further remote update appeared on return. With Claude Code and two subscribers only the requester got the prompt after rewind. File-only rewind sent neither client a prefill.

**Limits** · Used the platform text-input boundary for composition and marked caret taps. Native dictation needs an enabled device.

Implementation · [Conversation.cs](../../../src/Tcode/Conversation.cs) · [MessageDraft.cs](../../../src/Tcode/MessageDraft.cs) · [ConversationDictation.cs](../../../src/Tcode/ConversationDictation.cs) · [ConversationRewind.cs](../../../src/Tcode/ConversationRewind.cs) · [SessionRewind.cs](../../../src/Host/Sessions/SessionRewind.cs)

Checks · [PreeditTests.cs](../../../tests/UI/PreeditTests.cs) · [MessageDraftTests.cs](../../../tests/UI/MessageDraftTests.cs) · [ConversationRewindTests.cs](../../../tests/UI/ConversationRewindTests.cs)

### U16

**Live exercise** · Slash, skill and mention triggers offer provider commands, `$` skills, `@` paths and threads. Selection uses keyboard highlighting. Links escape Markdown and URI characters.

In a paired Linux window used Down and Tab to choose 乗車 [京都](rail) #5.md, then Enter to select 京都 [春] (2025). Checked both persisted links. Sent both through Codex and inspected the actual local model request for the encoded file and thread. A screenshot exposed square brackets rendered as formula boxes. Fixed escaping and opened a file containing brackets, an entity and dollar signs, then a thread from the transcript. Tab inserted /goal without sending. Selected a real Codex skill and opened /model.

**Limits** · The Codex agent used a local endpoint.

Implementation · [ConversationSuggestions.cs](../../../src/Tcode/ConversationSuggestions.cs) · [ConversationMarkdown.cs](../../../src/Tcode/ConversationMarkdown.cs) · [ConversationMath.cs](../../../src/Tcode/ConversationMath.cs) · [MarkdownTarget.cs](../../../src/Tcode/MarkdownTarget.cs)

Checks · [ComposerMentionTests.cs](../../../tests/UI/ComposerMentionTests.cs) · [MarkdownNavigationTests.cs](../../../tests/UI/MarkdownNavigationTests.cs) · [ConversationLogTests.cs](../../../tests/UI/ConversationLogTests.cs)

### U17

**Live exercise** · Local commands open `/model`, request idle `/compact` and set, edit, clear, pause or resume `/goal` where supported. Goal strip shows status, budget, time and checks.

On Linux held a Codex request open while setting a goal, editing only its objective, pausing and resuming via commands and buttons, then clearing it. Compacted while idle. Received 130 of 2 tokens used from a second Codex session and saw token budget reached. A real pi session offered no goal control, passed the unsupported commands to the harness and still opened the model picker. Verified Claude Code idle goal and compaction separately.

**Limits** · Local model endpoints, including a scripted Codex create_goal call.

Implementation · [ConversationCommands.cs](../../../src/Tcode/ConversationCommands.cs) · [ConversationGoal.cs](../../../src/Tcode/ConversationGoal.cs) · [TurnCommands.cs](../../../src/Host/Sessions/TurnCommands.cs) · [CodexEvents.cs](../../../src/Host/Providers/CodexEvents.cs) · [ClaudeTasks.cs](../../../src/Host/Providers/ClaudeTasks.cs)

Checks · [ComposerActionTests.cs](../../../tests/UI/ComposerActionTests.cs) · [NativeContractTests.cs](../../../tests/Host/Providers/NativeContractTests.cs)

### U18

**Live exercise** · Scheduling accepts `/later` with seconds, minutes, hours or local wall time, checks overflow and handles repeated and skipped times. Routing preserves attachments and distinguishes terminal context.

Selected ticket.md through the Fuju file chooser on Linux, scheduled Find my train Q612 at 03:07 local and switched to another thread. The Claude Code request reached the local endpoint at 03:07:01 with the ticket code and no slash prefix. Also scheduled 1h and seconds, cancelled a timer and rejected a missing body, zero, invalid wall time and overflow. The New York zone skipped 02:15 on 8 March 2026 and chose the second 01:30 on 1 November.

**Limits** · Exercised the time change with system timezone data and a supplied clock. Used the actual clock and agent for scheduled delivery.

Implementation · [ConversationCommands.cs](../../../src/Tcode/ConversationCommands.cs) · [ConversationAttachments.cs](../../../src/Tcode/ConversationAttachments.cs) · [MessageDraft.cs](../../../src/Tcode/MessageDraft.cs) · [TurnInput.cs](../../../src/Host/Sessions/TurnInput.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs)

Checks · [ConversationLogTests.cs](../../../tests/UI/ConversationLogTests.cs) · [ComposerMentionTests.cs](../../../tests/UI/ComposerMentionTests.cs) · [ComposerActionTests.cs](../../../tests/UI/ComposerActionTests.cs) · [SessionCommandTests.cs](../../../tests/Host/Sessions/SessionCommandTests.cs)

### U19

**Live exercise** · Model picker searches choices and shows loading, unavailable and empty states. Favorites distinguish accounts and ACP. Collaboration choices share the picker.

With pi 1.10.0 on Linux, used two separate homes exposing the same model ID with different labels. After selecting Work, Refresh originally returned no match. Refreshed again on the repaired build, starred only the Work and OpenCode 2.5.1 ACP models, reopened Favorites and searched each. The three real agent requests reached /business/v1/responses, /agent/v1/chat/completions and /v1/responses respectively. Expanded 12 more rows in Settings and changed the pi catalog on disk. A refresh showed the new label while keeping an unsubmitted model ID and the open list.

**Limits** · Local model endpoints. Missing programs, cached rows, account mismatch, disabling and re-enabling were checked separately. See the [captured picker](../../fuju-comparison/additional.md#account-specific-models-and-goal-budgets).

Implementation · [ConversationCatalog.cs](../../../src/Tcode/ConversationCatalog.cs) · [ConversationModels.cs](../../../src/Tcode/ConversationModels.cs) · [SettingsModelPicker.cs](../../../src/Tcode/SettingsModelPicker.cs) · [SettingsHarnessModels.cs](../../../src/Tcode/SettingsHarnessModels.cs) · [CatalogRefresh.cs](../../../src/Host/Providers/CatalogRefresh.cs) · [CatalogStore.cs](../../../src/Host/Providers/CatalogStore.cs)

Checks · [ModelPickerTests.cs](../../../tests/UI/ModelPickerTests.cs) · [HarnessPagesTests.cs](../../../tests/UI/HarnessPagesTests.cs) · [CatalogRefreshTests.cs](../../../tests/Host/Providers/CatalogRefreshTests.cs)

### U20

**Live exercise** · Compact controls include effort and permissions. Traits, fast mode and restart hints reflect advertised capabilities. Running, pending and unconfirmed options remain distinct.

On Linux, changed Claude Code 2.1.346 effort from Medium to Low with an HTTP request still open. The following request carried low. A separate run on the same native session applied effort without a relaunch and a window change with a relaunch. Paired a second Fuju client over iroh to a shared space with unrestricted approvals disabled. Bypass was disabled. A press left Manual selected and the next prompt completed. The compact and advertised speed cases cycle only the choices offered by a descriptor.

**Limits** · Speed tiers and the unconfirmed option state used controlled data. No paid fast-mode request.

Implementation · [ConversationTraits.cs](../../../src/Tcode/ConversationTraits.cs) · [ConversationPermissions.cs](../../../src/Tcode/ConversationPermissions.cs) · [ComposerOptions.cs](../../../src/Tcode/ComposerOptions.cs) · [SessionSelection.cs](../../../src/Host/Sessions/SessionSelection.cs) · [ClaudeSession.cs](../../../src/Host/Providers/ClaudeSession.cs)

Checks · [ComposerOptionTests.cs](../../../tests/UI/ComposerOptionTests.cs) · [SessionSelectionTests.cs](../../../tests/Host/Sessions/SessionSelectionTests.cs) · [CompactComposerLayoutTests.cs](../../../tests/UI/CompactComposerLayoutTests.cs)

### U21

**Live exercise** · Context meter distinguishes unobserved usage from zero. Details include total processing and limits. Window editing supports advertised presets, defaults and bounded custom values.

A fresh Claude Code 2.1.346 thread on Linux showed Unknown before the first request. Rejected 2k, set 400k during the request and inspected Pending and then the selected 400k entry. Restored Auto and sent a third prompt. The meter showed 127 of 1 million with less than 0.1% used. Total processing grew from 136 to 272 to 408. The transcript contained one 400k change after the repair, down from three.

**Limits** · A local Anthropic-compatible endpoint supplied usage to the real CLI. A separate case distinguished an observed zero from a missing reading.

Implementation · [ConversationContext.cs](../../../src/Tcode/ConversationContext.cs) · [ConversationContextEditor.cs](../../../src/Tcode/ConversationContextEditor.cs) · [ClaudeEvents.cs](../../../src/Host/Providers/ClaudeEvents.cs) · [SessionTimeline.cs](../../../src/Host/Sessions/SessionTimeline.cs) · [SessionSelection.cs](../../../src/Host/Sessions/SessionSelection.cs)

Checks · [ContextWindowTests.cs](../../../tests/UI/ContextWindowTests.cs) · [ClaudeEventTests.cs](../../../tests/Host/Providers/ClaudeEventTests.cs) · [TimelineTests.cs](../../../tests/Host/Sessions/TimelineTests.cs)

### U22

**Live exercise** · Workspace and branch controls distinguish checkout from a draft's worktree base and show read-only or blocked state. Relay confirmation names both providers.

In a Linux Git repository I selected a new worktree and changed its base from main to notes, which had its own tip. A Claude Code turn created tcode/trip at that tip. The primary checkout stayed on main. The disabled branch button ignored a click during the turn. I selected Codex and cancelled the relay. The dialog named both agents, the draft stayed in place and no new prompt reached the endpoint. Confirming sent the prior fare inquiry and the new seat request to Codex on the same worktree.

**Limits** · Real Git, Claude Code and Codex CLI with local model responses. Shared-space write restrictions were exercised separately.

Implementation · [ConversationQueue.cs](../../../src/Tcode/ConversationQueue.cs) · [Conversation.cs](../../../src/Tcode/Conversation.cs) · [SessionSelection.cs](../../../src/Host/Sessions/SessionSelection.cs) · [SessionRelay.cs](../../../src/Host/Sessions/SessionRelay.cs) · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs)

Checks · [CheckoutMenuTests.cs](../../../tests/UI/CheckoutMenuTests.cs) · [WorktreeTests.cs](../../../tests/Host/SourceControl/WorktreeTests.cs) · [RelayTests.cs](../../../tests/Traverse/RelayTests.cs)

### U23

**Live exercise** · Submit accepts text or ready attachments and contexts. Chips remove individual terminal selections and review comments. Enter and secondary Enter distinguish queue and steer. Phone release position also allows cancellation.

On Linux I removed one of two identical review chips, then sent the other alone. Repeated with duplicate two-line selections on a real shell. Only the second selection ID remained. Claude Code received one numbered excerpt. Enter queued text while Ctrl+Enter, clicking Steer and accessibility activation produced three steer requests. In a 390 × 844 Fuju client a tap and an accessibility activation both queued. Releasing below retained the typed message, releasing above steered it once. The local model endpoint received all intended messages.

**Limits** · The terminal range was supplied through capture_terminal_selection. Mobile gestures used the mounted compact shell on Linux. A first scratch script hit Escape before Enter and returned to Threads, as intended on a phone. The repeat used the visible send arrow.

Implementation · [Conversation.cs](../../../src/Tcode/Conversation.cs) · [ConversationPrimaryAction.cs](../../../src/Tcode/ConversationPrimaryAction.cs) · [ConversationQueue.cs](../../../src/Tcode/ConversationQueue.cs) · [MessageDraft.cs](../../../src/Tcode/MessageDraft.cs) · [TerminalWorkspaces.cs](../../../src/Host/Tools/Terminals/TerminalWorkspaces.cs) · [TurnInput.cs](../../../src/Host/Sessions/TurnInput.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs)

Checks · [ComposerActionTests.cs](../../../tests/UI/ComposerActionTests.cs) · [MessageDraftTests.cs](../../../tests/UI/MessageDraftTests.cs) · [TerminalTests.cs](../../../tests/Host/Tools/TerminalTests.cs) · [DiffContextTests.cs](../../../tests/UI/DiffContextTests.cs) · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs)

### U24

**Live exercise** · Queue rows show held status and allow steer, edit or drop as permitted. Editing and dragging wait for host removal before refill and guard in-flight actions.

While Claude Code was busy on Linux I queued a platform, ferry and train in the mounted Fuju window and dropped the train above the first item. I delayed host processing, edited the platform entry and continued typing during the wait. Only the restored words were selected. A second client identity saw train then ferry. I steered the ferry into the running turn. After releasing the local model response the endpoint saw both remaining messages, the queue emptied and the partial draft survived.

**Limits** · The second reader subscribed through the host protocol on the same machine. A paused host command loop supplied the delay. A separate two-client run dropped a message, replayed a delivery key on reconnect and confirmed the accepted order.

Implementation · [ConversationQueue.cs](../../../src/Tcode/ConversationQueue.cs) · [MessageDraft.cs](../../../src/Tcode/MessageDraft.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs)

Checks · [ComposerActionTests.cs](../../../tests/UI/ComposerActionTests.cs) · [MessageDraftTests.cs](../../../tests/UI/MessageDraftTests.cs) · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs)

### U25

**Live exercise** · Stop restores returned unsent text, images and files alongside current typing. Force termination needs confirmation if interruption goes unanswered.

On Linux I delayed initialization of a separate C# ACP process, dropped station.png and fares.md into Fuju, submitted, continued typing and pressed Stop. The old process exited before delivery. Both chips and both texts returned. After resubmitting I checked the PNG byte for byte in the ACP prompt and the Markdown path. I then had the process ignore session/cancel. After 15 seconds I kept waiting, confirmed the parent and child were still running, then confirmed Force terminate. Both exited and the visible thread said Interrupted.

**Limits** · The deliberately slow ACP program ran as a child with a real descendant. Its text-only mode received file paths. The second run advertised image support. Linux user processes only. I also forced a real Claude Code turn and saw a pending steer rejected and retained.

Implementation · [ConversationInterrupt.cs](../../../src/Tcode/ConversationInterrupt.cs) · [ConversationAttachments.cs](../../../src/Tcode/ConversationAttachments.cs) · [TurnCommands.cs](../../../src/Host/Sessions/TurnCommands.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs)

Checks · [InterruptedInputTests.cs](../../../tests/UI/InterruptedInputTests.cs) · [MessageDraftTests.cs](../../../tests/UI/MessageDraftTests.cs) · [ThreadManagementTests.cs](../../../tests/Host/Sessions/ThreadManagementTests.cs)

### U26

**Live exercise** · Files arrive from picker, paste or drop. Local folders and large files become paths. Remote uploads chunk, report failures, support retry and reject folders or over-limit files. Drop targeting uses the pane under the pointer.

I kept a partial message in the right pane, dropped a folder and a CSV just over 10 MiB in the inactive left pane, pasted a Markdown file and submitted without text. The Linux Claude Code request carried both paths and the Markdown reference. The right draft remained unchanged. In a paired iroh space I tried a folder and a sparse 256 MiB plus one byte file. The client refused both. I interrupted a 1,048,605-byte read after the first chunk, attempted Enter, changed threads and retried on return. The host had one identical file. Removing it cleared the upload and left the second draft intact.

**Limits** · The failed read came from a controlled storage stream. The devices were two profiles connected over the Linux loopback interface. The picker and mixed image run is recorded separately.

Implementation · [ConversationAttachments.cs](../../../src/Tcode/ConversationAttachments.cs) · [AttachmentUpload.cs](../../../src/Tcode/AttachmentUpload.cs) · [AttachmentImage.cs](../../../src/Tcode/AttachmentImage.cs) · [MessageDraft.cs](../../../src/Tcode/MessageDraft.cs) · [TurnInput.cs](../../../src/Host/Sessions/TurnInput.cs)

Checks · [AttachmentUploadTests.cs](../../../tests/UI/AttachmentUploadTests.cs) · [ClipboardAttachmentTests.cs](../../../tests/UI/ClipboardAttachmentTests.cs) · [AttachmentImageTests.cs](../../../tests/UI/AttachmentImageTests.cs)

### U27

**Live exercise** · Image preparation retains GIF and qualifying bytes, resizes oversized stills and supports transfer confirmation. Pending thumbnails reflect ongoing reads.

In a paired Linux space I cancelled a 3 MiB file at the large transfer prompt and found no host copy. Picked a screenshot, a 2100 × 8 GIF and a 4096 × 128 JPEG. While the first read waited all three pending names appeared. Enter showed a warning, left the text intact and delivered nothing. Switched threads, finished the reads, returned and saw the original order. PNG and GIF matched byte for byte on the host. The JPEG was 2048 × 64. The first send was refused. After correcting the host read scope, history preserved the order and Claude Code delivered all three images.

**Limits** · Fuju's mounted file picker returned real files or streams. I used a controlled direct route label for the confirmation and a paused stream for the long read. The iroh connection ran over loopback. The CLI performed its own conversion at the model boundary, delivering PNG at 1350 × 914, PNG at 2000 × 8 and JPEG at 2000 × 63.

Implementation · [ConversationAttachments.cs](../../../src/Tcode/ConversationAttachments.cs) · [AttachmentUpload.cs](../../../src/Tcode/AttachmentUpload.cs) · [AttachmentImage.cs](../../../src/Tcode/AttachmentImage.cs) · [Conversation.cs](../../../src/Tcode/Conversation.cs) · [HostFiles.cs](../../../src/Host/SourceControl/HostFiles.cs) · [WorkspaceAccess.cs](../../../src/Host/SourceControl/WorkspaceAccess.cs)

Checks · [AttachmentImageTests.cs](../../../tests/UI/AttachmentImageTests.cs) · [ClipboardAttachmentTests.cs](../../../tests/UI/ClipboardAttachmentTests.cs) · [AttachmentUploadTests.cs](../../../tests/UI/AttachmentUploadTests.cs) · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs)

### U28

**Live exercise** · Approval details show command and directory, file reads or changes, tools and plans. Options and restrictions preserve request and option IDs, cancellation and space policy. Plan feedback accepts prose in the composer.

On Debian Claude Code asked to create seats.md. With no Git repository the diff showed the proposed line before the write. Denying left the file absent and removed the preview. Repeated with a paired iroh space set to reviewed only. Tried Allow, Deny and Cancel from the guest. The owner still saw the exact request, and denying on the host dismissed it on the other screen. Typed plan feedback about Osaka appeared once in the next Claude request. An external ACP process offered only an always choice on a file read and received rail-r. Cancelling its next command returned cancelled for cancel-92.

**Limits** · Claude Code ran with a local model. The ACP process was a controlled C# peer. The restricted guest had project access with owner-only approvals. A separate host test covers read-only devices and plan review. The light and dark captures show both roles.

Implementation · [ConversationRequests.cs](../../../src/Tcode/ConversationRequests.cs) · [ConversationTimeline.cs](../../../src/Tcode/ConversationTimeline.cs) · [ToolsChangesPanel.cs](../../../src/Tcode/ToolsChangesPanel.cs) · [ToolsDiffSelection.cs](../../../src/Tcode/ToolsDiffSelection.cs) · [ClaudeRequests.cs](../../../src/Host/Providers/ClaudeRequests.cs) · [RemoteAccess.cs](../../../src/Host/Remote/RemoteAccess.cs)

Checks · [DiffReviewTests.cs](../../../tests/UI/DiffReviewTests.cs) · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs) · [AcpTests.cs](../../../tests/Host/Providers/AcpTests.cs) · [ClaudePlanTests.cs](../../../tests/Host/Providers/ClaudePlanTests.cs)

### U29

**Live exercise** · Questions distinguish asynchronous and blocking prompts, collapse and multi-select. Answer assembly handles single, multiple and typed answers. Optional replies may be empty.

In a three-part Claude Code form I typed Neither, chose Westbound, selected Wi-Fi and lunch, toggled luggage on and off, added bike space and paged back. The next CLI request had Westbound, Wi-Fi, Lunch, Bike space and Noon 12:10 with no luggage. The external ACP form rejected 55, accepted platform 5 as a number and omitted blank optional notes. In Codex I collapsed and reopened the asynchronous request, answered West and kept the next draft. The reply contained request_user_input_async, call_rail1 and index 0.

**Limits** · Real Codex and Claude Code executables used local responses. The ACP form used a separate controlled process.

Implementation · [ConversationRequests.cs](../../../src/Tcode/ConversationRequests.cs) · [ConversationPrimaryAction.cs](../../../src/Tcode/ConversationPrimaryAction.cs) · [Questionnaire.cs](../../../src/Tcode/Questionnaire.cs) · [ClaudeRequests.cs](../../../src/Host/Providers/ClaudeRequests.cs) · [AcpEvents.cs](../../../src/Host/Providers/AcpEvents.cs)

Checks · [QuestionnaireTests.cs](../../../tests/UI/QuestionnaireTests.cs) · [AcpFormTests.cs](../../../tests/Host/Providers/AcpFormTests.cs)

### U30

**Controlled case** · Dictation uses the device recognizer, including iOS, macOS and Windows. Revisions replace tentative words, preserve edits and wait for final speech before submit.

Mounted the Linux composer in en, ja and zh-CN. Supplied denied, ready, partial, final and finished recognition events to its voice controller. The denial notice used each locale. Editing inside a tentative word stopped replacement. Typing before it shifted the range. Pressing Send waited for final recognition. I read the decoded message delivered through Claude Code and found the final phrase in each language with no tentative text.

**Limits** · The recognizer and permission events were supplied by a driver. Linux has no native mic button. No physical Windows, macOS or iOS microphone, OS permission flow or acoustic accuracy check.

Implementation · [ConversationDictation.cs](../../../src/Tcode/ConversationDictation.cs) · [ConnectionDictation.cs](../../../src/Tcode/ConnectionDictation.cs) · [AppleDictation.cs](../../../src/Tcode/AppleDictation.cs) · [Conversation.cs](../../../src/Tcode/Conversation.cs) · [MessageDraft.cs](../../../src/Tcode/MessageDraft.cs)

Checks · [DictationTests.cs](../../../tests/UI/DictationTests.cs)

### U31

**Live exercise** · Timeline follow stops when the reader scrolls up. Jump and send can return to the tail. Paging preserves anchors and expanded rows despite repeated IDs.

Seeded 223 turns with the same lookup and answer IDs, including coalescible deltas. In a paired Fuju window I submitted another turn through Claude Code. While the reply streamed I scrolled to an older command, expanded it and received 35 new paragraphs. The first visible turn stayed at 640 px. Loading older records grew the list from 174 to 287 visible-source rows with the same key and expanded command. Jumped to the end, closed the first client and connected afresh. The final 1,139 characters matched exactly.

**Limits** · Debian and loopback iroh. The old journal and timing of the model response were controlled. Fuju.Testing mounts one application at a time, so the second connection followed disposal of the first.

Implementation · [Conversation.cs](../../../src/Tcode/Conversation.cs) · [ConversationLayout.cs](../../../src/Tcode/ConversationLayout.cs) · [ConversationLog.cs](../../../src/Tcode/ConversationLog.cs) · [ConversationPresentation.cs](../../../src/Tcode/ConversationPresentation.cs) · [HistoryWindow.cs](../../../src/Host/History/HistoryWindow.cs)

Checks · [ConversationViewportTests.cs](../../../tests/UI/ConversationViewportTests.cs) · [HistoryPagingTests.cs](../../../tests/UI/HistoryPagingTests.cs) · [TimelineProjectionTests.cs](../../../tests/UI/TimelineProjectionTests.cs)

### U32

**Live exercise** · Answers handle append, rewrite, shrink and clear. Markdown supports incremental parsing. Tables, lists, highlighted code and images coexist with selectable text.

Streamed a heading, C# block, table, prose and links into a paired Linux client through Codex. Changed April in the streamed heading to October in the final response. Checked the rendered correction, HTML table and exact Markdown on Ctrl+A and Ctrl+C. After reconnecting to the same host I repeated the copy and compared all 275 characters with the final answer.

**Limits** · The Codex CLI used a local Responses endpoint with six timed releases. Empty replacement and shrinking were exercised in the separate mounted stream tests.

Implementation · [ConversationMarkdown.cs](../../../src/Tcode/ConversationMarkdown.cs) · [ConversationPresentation.cs](../../../src/Tcode/ConversationPresentation.cs) · [SyntaxHighlighting.cs](../../../src/Tcode/SyntaxHighlighting.cs)

Checks · [MarkdownStreamTests.cs](../../../tests/UI/MarkdownStreamTests.cs) · [SyntaxHighlightingTests.cs](../../../tests/UI/SyntaxHighlightingTests.cs)

### U33

**Live exercise** · Math switches between rendering and TeX. Formula menus copy source. Mermaid keeps the last diagram during partial input and offers code or final errors.

On Debian Claude Code streamed a fraction in three pieces. I switched to source, copied LaTeX and switched back. Opened Mermaid source, returned to the drawing, then held a new edge without a target. The prior graph stayed visible. Closing the unfinished diagram displayed its source and the parser's line 3 error. A first raster capture had empty boxes even though the SVG contained both labels. With the bundled typeface registered the dark and light captures show Kyoto and Osaka.

**Limits** · Used local response timing and advanced the Fuju animation clock between pieces. This covers the Linux renderer and the shown graph, not font coverage for every script.

Implementation · [ConversationMath.cs](../../../src/Tcode/ConversationMath.cs) · [FormulaDrawing.cs](../../../src/Tcode/FormulaDrawing.cs) · [ConversationMarkdown.cs](../../../src/Tcode/ConversationMarkdown.cs) · [ConversationMermaid.cs](../../../src/Tcode/ConversationMermaid.cs) · [MermaidDrawing.cs](../../../src/Tcode/MermaidDrawing.cs)

Checks · [MarkdownStreamTests.cs](../../../tests/UI/MarkdownStreamTests.cs) · [MermaidDrawingTests.cs](../../../tests/UI/MermaidDrawingTests.cs) · [FormulaDrawingTests.cs](../../../tests/UI/FormulaDrawingTests.cs)

### U34

**Live exercise** · Links distinguish websites, host files and local or machine thread anchors. Menus and drag selection copy across mixed blocks in reading order. Phone long press offers copy, select all and link actions.

From a Codex reply on a paired host I dragged across prose, code, table cells and the next sentence. Clipboard order matched and ended inside that sentence. A link with an encoded space, line, column and fragment opened the host file. The link to position 93 initially opened the tail. With deferred positioning I reached Arrival gate 93 in the 160-entry remote thread. Tested the same navigation in ten independent local launches.

**Limits** · Used the real iroh client on loopback, a project file and a seeded destination journal. Touch context actions also have mounted coverage.

Implementation · [ConversationMarkdown.cs](../../../src/Tcode/ConversationMarkdown.cs) · [MarkdownTarget.cs](../../../src/Tcode/MarkdownTarget.cs) · [ConversationLayout.cs](../../../src/Tcode/ConversationLayout.cs) · [Conversation.cs](../../../src/Tcode/Conversation.cs)

Checks · [MarkdownNavigationTests.cs](../../../tests/UI/MarkdownNavigationTests.cs) · [MarkdownTargetTests.cs](../../../tests/UI/MarkdownTargetTests.cs) · [MarkdownContextTests.cs](../../../tests/UI/MarkdownContextTests.cs) · [HistoryPagingTests.cs](../../../tests/UI/HistoryPagingTests.cs)

### U35

**Live exercise** · Image viewer opens a preview while fetching the original. Fit, actual size, zoom keys, wheel, drag and pinch preserve the intended focal point. Cancel and retry handle slow transfers.

A real Claude Code reply linked an inline 2200 × 1100 PNG in an iroh space. Opened by pressing Enter on Platform map, kept the preview while receiving bytes, cancelled, then retried and received all 3,386,542 bytes. Fit was 60%, actual size 100%, mouse-wheel 125%. Checked the pointer and stationary finger anchors, panned, refit and pinched to 120%. Reopened with a pointer and pressed Escape while downloading. Both interruptions disposed the source after 131,072 bytes.

**Limits** · Debian, local model endpoint and paired client. The test host wrapped its normal original with a measured delayed stream. Touch points came from Fuju.Testing. The first accessible-name lookup failed, leading to a fix to the bounds and the alternate text.

Implementation · [ImageViewer.cs](../../../src/Tcode/ImageViewer.cs) · [ImageViewerStage.cs](../../../src/Tcode/ImageViewerStage.cs) · [ImageThumbnail.cs](../../../src/Tcode/ImageThumbnail.cs) · [ConversationMarkdown.cs](../../../src/Tcode/ConversationMarkdown.cs) · [ConnectionOriginal.cs](../../../src/Tcode/ConnectionOriginal.cs) · [RemoteStreams.cs](../../../src/Host/Remote/RemoteStreams.cs)

Checks · [ImageViewerTests.cs](../../../tests/UI/ImageViewerTests.cs) · [RemoteViewerTests.cs](../../../tests/UI/RemoteViewerTests.cs) · [OriginalStreamTests.cs](../../../tests/UI/OriginalStreamTests.cs) · [MarkdownNavigationTests.cs](../../../tests/UI/MarkdownNavigationTests.cs)

### U36

**Live exercise** · Copy and rewind live on prompts. Rewind preview filters scopes by harness and affected files. Fork and rewind divider expose supported history actions beside answers.

Copied the prompt in a real Claude Code session, forked the first of two replies and returned to the source. A clean checkpoint offered conversation only. The older one previewed a one-file restore. Rewound both turns and the edit and checked the prompt in the composer. Paired a second view over iroh and changed the thread on the host while the preview was open. The original action could no longer submit. Reopened and restored. With OpenCode, hid R113, changed threads and came back. Undid the rewind and checked the next provider request for R112, R113 and R114.

**Limits** · Debian, Claude Code 2.1.346 and OpenCode 2.5.1 with a local model endpoint, disposable Git working trees and a separate client profile. The first multi-turn Claude run restored the file but refused the conversation. Sending the last observed prompt checkpoint fixed the refusal.

Implementation · [ConversationRewind.cs](../../../src/Tcode/ConversationRewind.cs) · [ConversationTurns.cs](../../../src/Tcode/ConversationTurns.cs) · [ClaudeSession.cs](../../../src/Host/Providers/ClaudeSession.cs) · [OpenCodeSession.cs](../../../src/Host/Providers/OpenCodeSession.cs) · [SessionTimeline.cs](../../../src/Host/Sessions/SessionTimeline.cs) · [SessionRewind.cs](../../../src/Host/Sessions/SessionRewind.cs)

Checks · [ConversationRewindTests.cs](../../../tests/UI/ConversationRewindTests.cs) · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs) · [ConversationViewportTests.cs](../../../tests/UI/ConversationViewportTests.cs)

### U37

**Live exercise** · Typed work logs distinguish commands, edits, reads, searches, web, scripts, computer, preview, thread, harness, questions, visualization and unknown calls. Original output remains retrievable and copyable. Consecutive computer calls share the latest screenshot.

Ran seq 1 1400 in Codex's read-only sandbox, copied the command and all 5,893 output characters, switched threads and copied back identical contents. Opened one of two running commands from the rail. With Claude Code approved two successive preview_screenshot calls. A second Tcode connection rendered a real page in WebKitGTK, first with Train 612 and then Train 825. Both steps appeared and the latest thumbnail opened Train 825 at 100%. Expanded an unknown FindNearestStation call and copied both JSON fields and the original rejection.

**Limits** · Debian x64, Codex CLI and Claude Code 2.1.346 with local model endpoints. A dedicated X11 renderer used the application's WebKit surface and the normal preview request and reply path. Tested a local page in a network namespace with loopback only. The placeholder-only capture was replaced after enabling native decoding in the test window and waiting for the image.

Implementation · [ConversationWorkLog.cs](../../../src/Tcode/ConversationWorkLog.cs) · [ConversationTool.cs](../../../src/Tcode/ConversationTool.cs) · [ConversationToolDetails.cs](../../../src/Tcode/ConversationToolDetails.cs) · [ConversationCommand.cs](../../../src/Tcode/ConversationCommand.cs) · [ConversationCommandScreen.cs](../../../src/Tcode/ConversationCommandScreen.cs) · [HistoryModule.cs](../../../src/Host/History/HistoryModule.cs) · [McpPreview.cs](../../../src/Host/Tools/Mcp/McpPreview.cs)

Checks · [CommandCardTests.cs](../../../tests/UI/CommandCardTests.cs) · [ToolCardTests.cs](../../../tests/UI/ToolCardTests.cs) · [NativePreviewTests.cs](../../../tests/UI/NativePreviewTests.cs) · [PreviewTests.cs](../../../tests/Host/Tools/PreviewTests.cs)

### U38

**Live exercise** · Activity rail shows goals, plans, agents, commands, screen, changes, PRs and thread details when available. Short rails count overflow. Changed-file cards mark partial results and open diffs. Live command views subscribe at display width until closed.

With two real Codex read-only background commands and a later reply visible, opened the command by name from the rail. Observed one matching command_output subscription. Changed the width from 1540 to 825 and 1500. Columns went from 81 to 61 and back to 81. The rail hid and returned. Collapsing the card left zero subscriptions. Stopped one job, then the other. Confirmed 2, 1 and 0 active tasks with both light and dark appearances. In a separate 18-command history a 388px high window showed the nine newest plus 9 more. A 966px window exposed all 18. Jumped past intervening replies to command 15 and copied Platform-15.

**Limits** · Debian, Codex CLI 0.172.0-alpha.2 with the local model endpoint. The two running jobs were independent sleeps. The 18-command overflow case used a saved JSONL fixture and the normal host and Fuju client.

Implementation · [ToolsRail.cs](../../../src/Tcode/ToolsRail.cs) · [ToolsRailActivity.cs](../../../src/Tcode/ToolsRailActivity.cs) · [ConversationWorkLog.cs](../../../src/Tcode/ConversationWorkLog.cs) · [ConversationCommandScreen.cs](../../../src/Tcode/ConversationCommandScreen.cs) · [ConversationActivity.cs](../../../src/Tcode/ConversationActivity.cs) · [TerminalCommandFeed.cs](../../../src/Host/Tools/Terminals/TerminalCommandFeed.cs)

Checks · [CommandCardTests.cs](../../../tests/UI/CommandCardTests.cs) · [ActivityRailTests.cs](../../../tests/UI/ActivityRailTests.cs)

### U39

**Live exercise** · Local and remote agents expose stop, settle, cancel or stop-background according to state. Agent cards open beside the lead. Phone navigation returns to the lead's reading position.

Approved a nested Claude Code run from the lead and checked that two native Agent tool calls produced distinct linked child sessions. Opened the child and grandchild in desktop panes. At 390 × 844 opened both again, pressed Back and swiped from the left edge. The first visible lead record matched the one before leaving. Repeated this with both themes. Interrupted and settled dispatched work on a paired device via desktop actions and the compact menu. The row moved to Settled (1). A separate 68-record check started midway through the lead and kept the same visible record after returning.

**Limits** · Debian x64, Linux text rendering, compact and desktop Fuju, local iroh, Claude Code 2.1.346 against a loopback model. The 68-record history is a fixture. No physical phone in this run. Cross-host dispatch and control are also covered in the remote inventory.

Implementation · [AgentPanel.cs](../../../src/Tcode/AgentPanel.cs) · [AgentRoster.cs](../../../src/Tcode/AgentRoster.cs) · [CompactAgentNavigation.cs](../../../src/Tcode/CompactAgentNavigation.cs) · [ChatHeader.cs](../../../src/Tcode/ChatHeader.cs) · [SettingsLayout.cs](../../../src/Tcode/SettingsLayout.cs) · [Conversation.cs](../../../src/Tcode/Conversation.cs) · [AgentReports.cs](../../../src/Host/Sessions/AgentReports.cs) · [MachineCallbacks.cs](../../../src/Host/Remote/MachineCallbacks.cs)

Checks · [AgentPanelTests.cs](../../../tests/UI/AgentPanelTests.cs) · [CompactAgentNavigationTests.cs](../../../tests/UI/CompactAgentNavigationTests.cs) · [CompactNavigationTests.cs](../../../tests/UI/CompactNavigationTests.cs) · [CompactComposerLayoutTests.cs](../../../tests/UI/CompactComposerLayoutTests.cs) · [AgentLifecycleTests.cs](../../../tests/Host/Sessions/AgentLifecycleTests.cs) · [MachineDeliveryTests.cs](../../../tests/Host/Tools/MachineDeliveryTests.cs)

### U40

**Live exercise** · Lead callback cards show reports, pending approval, questions, settled answers and requests handled elsewhere. Child responses can be delivered on the lead.

From a paired shared space, opened Show request and chose West in the sole active form for a Claude Code question. Checked the tool result, one resolution on the child and one settlement on the lead. Opened the source beside the lead and checked Train · West. In a second run the owner answered East. The first device lost its answer controls and the host rejected the stale West reply with unknown_user_input. Settled the child and checked that completed work no longer offered stop or settle.

**Limits** · Debian, Claude Code 2.1.346, loopback model and two real iroh endpoints. The parent link for the questionnaire was set in imported metadata. The nested approval in U39 used live Agent tool calls.

Implementation · [ConversationCallbacks.cs](../../../src/Tcode/ConversationCallbacks.cs) · [ConversationRequests.cs](../../../src/Tcode/ConversationRequests.cs) · [ConversationNoticeParser.cs](../../../src/Tcode/ConversationNoticeParser.cs) · [AgentReports.cs](../../../src/Host/Sessions/AgentReports.cs) · [SessionProjections.cs](../../../src/Host/Sessions/SessionProjections.cs) · [TurnCommands.cs](../../../src/Host/Sessions/TurnCommands.cs)

Checks · [ConversationCallbackTests.cs](../../../tests/UI/ConversationCallbackTests.cs) · [AgentLifecycleTests.cs](../../../tests/Host/Sessions/AgentLifecycleTests.cs) · [QuestionnaireTests.cs](../../../tests/UI/QuestionnaireTests.cs) · [AgentPanelTests.cs](../../../tests/UI/AgentPanelTests.cs)

### U41

**Live exercise** · Control, model and relay notices retain attribution and unreadable-record warnings. Withheld entries show size and available load, cancel, failure and retry states. Error cards offer copy, capacity retry or limit-reset scheduling and cancellation.

Connected a separate device profile over iroh to a shared checkout. Loaded a withheld 16.0 MB record, cancelled after 131,072 bytes, and fetched the full 16,777,443 bytes on retry. Checked that the text replaced the placeholder. Opened a second thread with Codex to Claude Code handoff, expanded its original prompt, copied the quota error and scheduled a continuation. Cancelled from the host. The paired view removed the queued message and offered scheduling again. At 390 × 844 repeated cancellation after 262,144 bytes, retry, scheduling and removal from the other device.

**Limits** · Debian, real application, renderer, iroh transport and storage. The large metadata field, handoff, error and reset time came from imported history. The source delayed its first read. No live vendor quota or reset was consumed.

Implementation · [ConversationNotices.cs](../../../src/Tcode/ConversationNotices.cs) · [ConversationRecovery.cs](../../../src/Tcode/ConversationRecovery.cs) · [ConversationWithheld.cs](../../../src/Tcode/ConversationWithheld.cs) · [HistoryWindow.cs](../../../src/Host/History/HistoryWindow.cs) · [ConnectionOriginal.cs](../../../src/Tcode/ConnectionOriginal.cs)

Checks · [OriginalStreamTests.cs](../../../tests/UI/OriginalStreamTests.cs) · [TimelineNoticeTests.cs](../../../tests/UI/TimelineNoticeTests.cs)

### U42

**Live exercise** · Settings sections separate device and machine scope, apply capability and access filters and limit restricted views to General and Archived. Host switching carries eligible sections. Compact settings fold advanced entries.

Switched between two full hosts while editing a padded device name, reopened Threads on the first host and checked the trimmed name. A shared workspace offered General and Archived only. Advanced sections appeared again on the full host. No device fields reached the three machine profiles.

**Limits** · Linux desktop with three local iroh hosts.

Implementation · [Settings.cs](../../../src/Tcode/Settings.cs) · [SettingsAccess.cs](../../../src/Tcode/SettingsAccess.cs) · [SettingsLayout.cs](../../../src/Tcode/SettingsLayout.cs)

Checks · [SettingsAccessTests.cs](../../../tests/UI/SettingsAccessTests.cs) · [ThreadSettingsIntegrationTests.cs](../../../tests/UI/ThreadSettingsIntegrationTests.cs)

### U43

**Live exercise** · General exposes device name, remote attachment ceiling, desktop notifications and system, light or dark appearance. Older profiles adopt preferences once and surface unreadable device files.

Tried six invalid ceilings including a fractional value and a 32-bit overflow. The saved cap remained 12 MiB. Toggled notifications, reset them and selected dark, light and system. Reopened an adopted Japanese profile twice and checked that overrides and an unknown preference survived. A malformed file stayed intact and produced an error.

**Limits** · The notification control was exercised without a system tray daemon.

Implementation · [SettingsDevice.cs](../../../src/Tcode/SettingsDevice.cs) · [DevicePreferences.cs](../../../src/Tcode/DevicePreferences.cs)

Checks · [DevicePreferencesTests.cs](../../../tests/UI/DevicePreferencesTests.cs) · [DeviceSettingsTests.cs](../../../tests/UI/DeviceSettingsTests.cs)

### U44

**Live exercise** · English, Simplified Chinese and Japanese follow system locale or an override. CJK font fallbacks and permission translation support localized UI. Live changes update open controls.

Switched an open palette and Claude Code permission dialog from English to Chinese, Japanese and back. Checked CJK rendering, keyboard focus and the retained Kyoto query. Requested missing PR 9009 over HTTPS from a local Gitea server in each language. Corrected stale controls and the wrong Chinese noun.

**Limits** · Linux fonts, both appearances. Permission options from the client catalog. No inference required. Automated coverage checks pass-through diagnostics.

Implementation · [PaletteView.cs](../../../src/Tcode/PaletteView.cs) · [ConversationPermissions.cs](../../../src/Tcode/ConversationPermissions.cs) · [Locale.cs](../../../src/Tcode/Locale.cs) · [ToolsPrLifecycle.cs](../../../src/Tcode/ToolsPrLifecycle.cs)

Checks · [DeviceSettingsTests.cs](../../../tests/UI/DeviceSettingsTests.cs) · [LocaleTests.cs](../../../tests/UI/LocaleTests.cs)

### U45

**Live exercise** · Thread behavior covers title model selection, delete confirmation, scroll on send, long commands, background behavior on steer and resuming at limit reset. Project and panel options set creation and start directories, live commands and wrapping.

Changed the thread and panel switches on Studio, reset only deletion confirmation and checked that Laptop kept its own values. Selected Claude Sonnet 5.5 and restored Automatic. Set separate creation and browsing directories and found the marker folder in the project chooser.

**Limits** · Exercised the title model selection and host persistence without requesting a generated title.

Implementation · [Settings.cs](../../../src/Tcode/Settings.cs) · [SettingsModelPicker.cs](../../../src/Tcode/SettingsModelPicker.cs) · [SettingsProjects.cs](../../../src/Tcode/SettingsProjects.cs)

Checks · [ThreadSettingsIntegrationTests.cs](../../../tests/UI/ThreadSettingsIntegrationTests.cs)

### U46

**Live exercise** · Settlement offers off, suggest and explicit signals, age and merge rules. Project overrides include inherited, never and explicit days.

Tried all three settlement modes. Checked the 7.5-day fallback after invalid input, the 90-day ceiling, a Never override and a 4.25-day override with inherited merge behavior. Removed the override. Fixed a lost press when a host refresh landed while adding a project.

**Limits** · Real paired hosts with host tests for effective rule evaluation.

Implementation · [SettingsThreadRules.cs](../../../src/Tcode/SettingsThreadRules.cs) · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs)

Checks · [ThreadSettingsIntegrationTests.cs](../../../tests/UI/ThreadSettingsIntegrationTests.cs) · [SettlementTests.cs](../../../tests/Host/Preferences/SettlementTests.cs)

### U47

**Live exercise** · Archive pages group entries by project with creation and archive dates, restore and permanent deletion. Bulk confirmation counts unarchived descendants. Worktree cleanup honors the host's sharing result.

Paged through 51 archives, restored one and cancelled bulk deletion of 50 remaining archives and an active child. Deleted an archived thread sharing a Git worktree. The other session, checkout and unsaved file survived.

**Limits** · Temporary repository and isolated profile. Separate tests cover unshared cleanup.

Implementation · [SettingsArchive.cs](../../../src/Tcode/SettingsArchive.cs) · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs)

Checks · [ArchiveIntegrationTests.cs](../../../tests/UI/ArchiveIntegrationTests.cs) · [ArchiveWorkflowTests.cs](../../../tests/UI/ArchiveWorkflowTests.cs) · [ThreadDeletionTests.cs](../../../tests/UI/ThreadDeletionTests.cs)

### U48

**Live exercise** · Maintenance shows storage migration progress and space waits, plus inactive frame throttling. Disk measurement retains previous per-host and provider totals on refresh. Confirmed reset touches host and device preferences.

The maintenance view showed a space wait on a live copy of the released database. Added 512 KiB of attachments, remeasured and checked the increase from 132 to 644 KiB while retaining the worktree and provider breakdown. Cancelled reset and verified the attachment ceiling. Confirmed reset on an isolated host and checked navigation, favorites, unknown keys and project survival. Two X11 windows received continuous updates for 1.5 s per phase. The active, throttled, unrestricted and refocused windows drew 89, 16, 89 and 90 frames respectively.

**Limits** · Debian 13. Reset can disconnect remote hosts when listener settings change. The prompt warns about this. Frame counts describe X11 only.

Implementation · [Settings.cs](../../../src/Tcode/Settings.cs) · [SettingsDiskUsage.cs](../../../src/Tcode/SettingsDiskUsage.cs) · [DesktopFrames.cs](../../../src/Tcode/DesktopFrames.cs) · [DevicePreferences.cs](../../../src/Tcode/DevicePreferences.cs) · [HostSettings.cs](../../../src/Host/Preferences/HostSettings.cs) · [PreferencesModule.cs](../../../src/Host/Preferences/PreferencesModule.cs) · [HistoryMigration.cs](../../../src/Host/Storage/HistoryMigration.cs)

Checks · [DiskUsageTests.cs](../../../tests/Host/Preferences/DiskUsageTests.cs) · [ResetSettingsTests.cs](../../../tests/Host/Preferences/ResetSettingsTests.cs) · [ProfileStoreTests.cs](../../../tests/Host/Storage/ProfileStoreTests.cs) · [DesktopFramesTests.cs](../../../tests/UI/DesktopFramesTests.cs)

### U49

**Live exercise** · Usage cards refresh supported enabled profiles, display host-relative freshness and distinguish no profiles. Application update opens the release URL for the announced version.

Used two Claude Code homes on a paired Linux machine. Disabled West and kept East visible. Disabled East, checked the empty page, enabled East and refreshed. Kept the 27% and 40% windows through a failed refresh. Recovered and confirmed there was no West entry. Followed View release through Fuju's URI launcher and matched its address against GitHub's v0.5.8 release.

**Limits** · Local account subprocess with controlled limits. The announced version came from an injected older installation and release snapshot. Fuju recorded the target without opening the operating system browser.

Implementation · [SettingsProviders.cs](../../../src/Tcode/SettingsProviders.cs) · [ApplicationUpdates.cs](../../../src/Tcode/ApplicationUpdates.cs) · [ProfileUsage.cs](../../../src/Host/Providers/ProfileUsage.cs) · [CatalogRefresh.cs](../../../src/Host/Providers/CatalogRefresh.cs) · [ReleaseChecks.cs](../../../src/Host/Preferences/ReleaseChecks.cs)

Checks · [ProfileCheckTests.cs](../../../tests/Host/Providers/ProfileCheckTests.cs) · [AccountUsageTests.cs](../../../tests/Host/Providers/AccountUsageTests.cs) · [ReleaseChecksTests.cs](../../../tests/Host/Preferences/ReleaseChecksTests.cs)

### U50

**Live exercise** · Control separates enabled state, machines, visualization and allowed agents. Choices distinguish native models from ACP agents. Child approval and worktrees are separate from paged activity filters.

Toggled Control, machine access and visualization. Limited available agents to Claude Sonnet 5.5 and one of two ACP agents. Set manual approvals and dedicated worktrees. On a paired machine with 154 audit records, filtered by thread then action. Loaded 50, 100 and 101 matching renames. Tested an empty intersection, cleared the thread filter, loaded 52 terminal actions, refreshed and opened a target thread. The detail omitted terminal input.

**Limits** · Imported activity and isolated profiles on Debian. Grant configuration did not launch those agents. The host tools are exercised separately.

Implementation · [SettingsControl.cs](../../../src/Tcode/SettingsControl.cs) · [SettingsControlModels.cs](../../../src/Tcode/SettingsControlModels.cs) · [SettingsControlActivity.cs](../../../src/Tcode/SettingsControlActivity.cs) · [ControlTools.cs](../../../src/Host/Tools/Control/ControlTools.cs)

Checks · [ControlActivityTests.cs](../../../tests/UI/ControlActivityTests.cs) · [ControlLifecycleTests.cs](../../../tests/Host/Tools/ControlLifecycleTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs)

### U51

**Live exercise** · Collaboration plans pick a lead and distinct members, name, save and remove plans. Role templates and mandates support effort choices and lead restore. Guides allow research, editing and template refresh.

Refreshed templates from the repository on a paired host. Replaced then restored the default lead instructions. Created Kyoto planning with Claude Opus 5.5 as decision model, Claude Sonnet 5.5 as a distinct reviewer, a custom mandate and low plus high effort. Verified the persisted plan, edited the guide and opened a separate 1,214-character research draft with the correct model ID. Selected the plan from a thread's model list, checked the host session's collaboration ID, removed the plan and checked that its guide remained.

**Limits** · Debian, light and dark. These settings checks used the Claude catalog and did not send the draft. L44–L45 cover agent work and an older template cache.

Implementation · [SettingsCollaboration.cs](../../../src/Tcode/SettingsCollaboration.cs) · [SettingsControl.cs](../../../src/Tcode/SettingsControl.cs) · [SettingsModelPicker.cs](../../../src/Tcode/SettingsModelPicker.cs) · [ConversationCatalog.cs](../../../src/Tcode/ConversationCatalog.cs) · [Collaborations.cs](../../../src/Host/Sessions/Collaborations.cs)

Checks · [CollaborationIntegrationTests.cs](../../../tests/UI/CollaborationIntegrationTests.cs) · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs)

### U52

**Live exercise** · Browser settings control availability, home URL and evaluation. Computer use separates enabling, image mode, input and agent cursor. Local grants support recheck and relaunch. Remote status expires on failed checks.

In a Debian desktop client, disabled and re-enabled Preview, changed the home URL, disabled JavaScript evaluation and checked the stored values on the paired host. Toggled computer access, input and the agent cursor separately. Selected Never, Always and Auto. The Recheck control reported Linux as unsupported, the disconnected host showed unknown permissions, and reconnect restored the platform response. Repeated in both themes.

**Limits** · No permission grant was requested on the Linux host. Native macOS TCC prompts, changing Accessibility and Screen Recording access in System Settings and relaunch after a grant need a person at a Mac. No harness run was required.

Implementation · [Settings.cs](../../../src/Tcode/Settings.cs) · [SettingsPermissions.cs](../../../src/Tcode/SettingsPermissions.cs) · [ComputerUsePermissions.cs](../../../src/Host/Tools/Computer/ComputerUsePermissions.cs) · [WorkspaceConnection.cs](../../../src/Tcode/WorkspaceConnection.cs)

Checks · [ComputerTests.cs](../../../tests/Host/Tools/ComputerTests.cs) · [MobileLifecycleTests.cs](../../../tests/UI/MobileLifecycleTests.cs)

### U53

**Live exercise** · Attention fires once per new wait while away. Optional desktop notifications return to the thread. Host-specific operation notices update in place and offer the appropriate retry, cancel or update action.

Opened an X11 window and two iroh hosts on Debian 13 with a controlled Codex app-server. With another window focused, one approval set the X11 urgency bit and posted one real Dunst 1.12.2 notification. A rename did not duplicate it. The default action opened the right machine and chat. Focus cleared urgency and switching away did not replay it. The other host, using the same thread ID, posted a separate notice which closed on resolution. In the second workspace I cancelled a pending Grok plugin installation on the first host and retried its failed Git pull. Only the first host received both commands and the working tree reached the publisher's commit.

**Limits** · Xvfb and a private session bus. Dunst's action-only command leaves the popup visible. I used its default middle click to invoke and close. Plugin trust used a controlled CLI, Git used two actual local repositories. P46–P47 cover provider updates. No Windows, macOS or mobile notification center was driven.

Implementation · [ApprovalAttention.cs](../../../src/Tcode/ApprovalAttention.cs) · [WindowFocus.cs](../../../src/Tcode/WindowFocus.cs) · [SettingsDevice.cs](../../../src/Tcode/SettingsDevice.cs) · [RuntimeOperations.cs](../../../src/Tcode/RuntimeOperations.cs) · [RuntimeNotifications.cs](../../../src/Tcode/RuntimeNotifications.cs)

Checks · [ApprovalAttentionTests.cs](../../../tests/UI/ApprovalAttentionTests.cs) · [RuntimeTextTests.cs](../../../tests/UI/RuntimeTextTests.cs) · [MobileLifecycleTests.cs](../../../tests/UI/MobileLifecycleTests.cs) · [PluginTests.cs](../../../tests/Host/Providers/PluginTests.cs)

### U54

**Live exercise** · Desktop windows restore bounds and distinguish macOS window close from quit. Quit confirmation covers active and background local work. Caption placement respects Windows controls and macOS traffic lights.

On Debian 13 with Xvfb, Xfwm4 and WebKitGTK I moved the native window to (218, 153), resized it to 1160 × 825, navigated Preview to a local timetable and maximized to 1920 × 1176. In both themes it launched again maximized and restored the size and position. Before the fix it returned to 1080 × 720. During a controlled Codex turn I cancelled Alt+F4, saw it continue, then confirmed a second close. With Claude Code and a local model I moved a timed shell job to the background, let the turn finish, cancelled the distinct background warning and then confirmed it.

**Limits** · Three native Linux opens per theme including the Codex case. Claude Code ran on the mounted Linux client with an isolated home. Native Windows and macOS interaction is separate from Linux. No multi-monitor handoff or physical traffic-light interaction here.

Implementation · [MainApp.cs](../../../src/Tcode/MainApp.cs) · [DevicePreferences.cs](../../../src/Tcode/DevicePreferences.cs) · [Machines.cs](../../../src/Tcode/Machines.cs) · [DesignMacWindow.cs](../../../src/Tcode/DesignMacWindow.cs) · [WorkspaceActions.cs](../../../src/Tcode/WorkspaceActions.cs) · [Design.cs](../../../src/Tcode/Design.cs)

Checks · [DesktopLifecycleTests.cs](../../../tests/UI/DesktopLifecycleTests.cs) · [DevicePreferencesTests.cs](../../../tests/UI/DevicePreferencesTests.cs) · [DesktopTests.cs](../../../tests/Published/DesktopTests.cs) · [ToolDockTests.cs](../../../tests/UI/ToolDockTests.cs)

### U55

**Live exercise** · Accessible controls expose labels, selected and disabled states and press actions. Focus restoration respects existing keyboard ownership. Touch selection supports draggable handles.

On the native Debian desktop with Orca and AT-SPI I read the thread's selected state and the empty composer's disabled send button. A stray zero-sized menu anchor disappeared. I focused Add project through AT-SPI and invoked it. Escape returned to the same button, Space reopened the picker and Escape returned focus again. With the real Claude Code CLI, local model and Linux text renderer I held the first word of a reply, dragged the end handle through the period and copied the whole sentence. Four independent processes passed in each theme.

**Limits** · Orca ran with speech and braille output disabled. The accessibility bus and keyboard were real. Touch was injected through Fuju. The first exploratory gesture hit a streaming text node before replacement. After waiting for the final turn footer I observed its baseline move by 14 pixels and reacquired the node before dragging. No physical touchscreen or VoiceOver check.

Implementation · [Design.cs](../../../src/Tcode/Design.cs) · [Sidebar.cs](../../../src/Tcode/Sidebar.cs) · [SidebarThreadRow.cs](../../../src/Tcode/SidebarThreadRow.cs) · [ChatHeader.cs](../../../src/Tcode/ChatHeader.cs) · [WindowMenuAnchor.cs](../../../src/Tcode/WindowMenuAnchor.cs) · [ToolsChrome.cs](../../../src/Tcode/ToolsChrome.cs) · [SettingsDialog.cs](../../../src/Tcode/SettingsDialog.cs)

Checks · [SidebarIntegrationTests.cs](../../../tests/UI/SidebarIntegrationTests.cs) · [MarkdownContextTests.cs](../../../tests/UI/MarkdownContextTests.cs) · [ToolDockTests.cs](../../../tests/UI/ToolDockTests.cs)

### U56

**Live exercise** · Mobile lifecycle parks connections once on background and reconnects on return. Keyboard cover preserves focus and keeps question fields visible. Haptics distinguish long press, threshold and selection.

Two paired iroh hosts on Debian resumed their own same-named thread and delivered each pending write once. Android API 35 cycled the app between background and foreground ten times without replacing its process. The iPhone simulator restored a saved thread. I answered a local ACP form in Fuju on Linux, turned a phone through 390, 844 and 740 pixels and a tablet through 834, 1194 and 1000, then returned both to portrait. The phone kept the editor. The tablet restored its selection across the sidebar change. Both sent platform 5. See the [rotation frames](../../fuju-comparison/additional.md#answering-an-agent-during-rotation).

**Limits** · The Linux window supplied safe area and keyboard insets. No physical vibration, carrier handover or live hardware keyboard check. The gesture thresholds use native feedback when the OS permits it.

Implementation · [WorkspaceLifecycle.cs](../../../src/Tcode/WorkspaceLifecycle.cs) · [WorkspaceConnection.cs](../../../src/Tcode/WorkspaceConnection.cs) · [GestureFeedback.cs](../../../src/Tcode/GestureFeedback.cs) · [Design.cs](../../../src/Tcode/Design.cs) · [Conversation.cs](../../../src/Tcode/Conversation.cs) · [ConversationRequests.cs](../../../src/Tcode/ConversationRequests.cs) · [ConversationPrimaryAction.cs](../../../src/Tcode/ConversationPrimaryAction.cs) · [CompactThreadSwipe.cs](../../../src/Tcode/CompactThreadSwipe.cs) · [ArrangeThreads.cs](../../../src/Tcode/ArrangeThreads.cs) · [ConversationQueue.cs](../../../src/Tcode/ConversationQueue.cs)

Checks · [CompactComposerLayoutTests.cs](../../../tests/UI/CompactComposerLayoutTests.cs) · [MobileLifecycleTests.cs](../../../tests/UI/MobileLifecycleTests.cs) · [SidebarIntegrationTests.cs](../../../tests/UI/SidebarIntegrationTests.cs) · [ThreadUndoTests.cs](../../../tests/UI/ThreadUndoTests.cs) · [ComposerActionTests.cs](../../../tests/UI/ComposerActionTests.cs)

### U57

**Live exercise** · iPhone and iPad scenes handle incoming URLs, network return and frame suspension. Native UI applies safe areas, keyboard cover, system paste and edge back. Services handle LAN browsing, QR, photos and documents.

The iPhone 17 simulator on iOS 27.2 paired, restored history after backgrounding, retained a thread after an incomplete swipe and cancelled Files and Photos five times each. Pasting added a single verified 1024 × 1024 image. Cold and warm links opened pairing.

**Limits** · No physical iPad or camera QR exercise.

Implementation · [PairLinks.cs](../../../src/Mobile/iOS/PairLinks.cs) · [PhotoLibrary.cs](../../../src/Mobile/iOS/PhotoLibrary.cs) · [PasteImageButton.cs](../../../src/Mobile/iOS/PasteImageButton.cs)

Checks · [MobileLifecycleTests.cs](../../../tests/UI/MobileLifecycleTests.cs)

### U58

**Live exercise** · Android shell handles system Back, emoji fallback and scrolling screenshots. Input and lifecycle bridge IME composition, insets, refresh, thermal and power changes. Native services provide word boundaries, multicast discovery, QR and pickers.

On the Android 15 emulator, exercised pairing, resume, the system photo and document pickers, an uploaded attachment and long screenshot capture. The system Back action returned to the thread.

**Limits** · No physical device thermal event, camera QR or vendor IME comparison.

Implementation · [MainActivity.cs](../../../src/Mobile/Android/MainActivity.cs) · [PhotoLibrary.cs](../../../src/Mobile/Android/PhotoLibrary.cs) · [ScrollCapture.cs](../../../src/Mobile/Android/ScrollCapture.cs)

Checks · [MobileLifecycleTests.cs](../../../tests/UI/MobileLifecycleTests.cs)

### U59

**Live exercise** · Browser device state persists preferences, host choice and outbox. File picker and downloads, drop position and touch keyboard recovery remain browser-local.

I used Chromium 156 on Debian with the published Tryanks.Fuju.Web client over loopback TLS. With focus in the left pane, I dropped 2,097,169 bytes on the right. Only the second session received them, byte-for-byte. Removal discarded the host copy. I cancelled and reopened the browser chooser for a document and a PNG and verified both uploads. On a 390 × 844 touch viewport I re-tapped the active editor, kept a Chinese draft and a train emoji, replaced the live composition and reopened the same draft. Markdown downloaded with the expected file name and heading. Two tabs reopened after host restart with both pending renames and no duplicate deliveries. Ten installed-client cases passed in three successive runs.

**Limits** · Chromium's native file system APIs were disabled by managed policy. With the ordinary file input, Playwright supplied the chosen files and checked the real host copies. The separate GTK dialog returned cancel on selection even on a standalone input. The touch trace recorded focus restoration and no blur during composition. I did not observe a physical phone keyboard.

Implementation · [BrowserStorage.cs](../../../src/Web/BrowserStorage.cs) · [BrowserSession.cs](../../../src/Web/BrowserSession.cs) · [BrowserInput.cs](../../../src/Web/BrowserInput.cs) · [BrowserAttachments.cs](../../../src/Tcode/BrowserAttachments.cs) · [BrowserDownloads.cs](../../../src/BrowserPlatform/BrowserDownloads.cs) · [ConnectionBrowser.cs](../../../src/Tcode/ConnectionBrowser.cs) · [ConversationAttachments.cs](../../../src/Tcode/ConversationAttachments.cs)

Checks · [BrowserTests.cs](../../../tests/Published/BrowserTests.cs) · [BrowserServerTests.cs](../../../tests/Host/Web/BrowserServerTests.cs) · [BrowserInvitationTests.cs](../../../tests/Host/Web/BrowserInvitationTests.cs)

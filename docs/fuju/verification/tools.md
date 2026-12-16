# MCP, terminals and preview

[Original behavior and acceptance steps](../tools-map.md) · [Environments and status definitions](README.md) · [Gallery](../../fuju-comparison/README.md)

### T01

**Live exercise** · Five MCP servers share one loopback listener. Computer Use is optional. Thread registrations support suspension, resumption and revocation with distinct errors.

On Debian I ran two Claude Code 2.1.346 processes against one host with a local model endpoint. One sent its turn through a paired iroh guest. Both listed five services on one listener. Removing the guest's Preview, Computer Use and remote Git grants returned 403 on precisely those three lists. Both other lists and all five lists for the local thread stayed accessible. Restoring the grants returned 200. After terminating the guest harness, all five of its registrations returned 401. The local agent finished normally. I checked 40 list responses, tool names and both client requests.

**Limits** · Loopback iroh and local model responses. This checks the registration lifecycle. It does not exercise native desktop input.

Implementation · [McpGateway.cs](../../../src/Host/Tools/Mcp/McpGateway.cs) · [McpBindings.cs](../../../src/Host/Tools/Mcp/McpBindings.cs) · [McpServer.cs](../../../src/Host/Tools/Mcp/McpServer.cs) · [SpacePolicy.cs](../../../src/Host/Remote/SpacePolicy.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs)

Checks · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs) · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs)

### T02

**Live exercise** · Provider and setting gates control registration and instruction delivery. Native Computer Use skips the duplicate service.

I ran Codex CLI 0.172.0-alpha.2 and Claude Code 2.1.346 against local model endpoints on Debian. I matched all tool names and six instruction blocks in each request to the host disclosure. Claude received 57 tools. Codex received 49, with no duplicate Computer Use. I disabled four services and launched each again. Both received exactly the five pull request tools and two instruction blocks. In three more launches I sent only the Preview endpoint to a local service returning HTTP 503. Codex, Claude and pi each finished a turn with the remaining 37 names, omitting all 12 Preview tools. pi also reported the failed server in a warning.

**Limits** · The 503 was deliberate and used a test endpoint injected into the provider launch. The harness processes and other MCP connections were real. The local model returned scripted replies.

Implementation · [McpGateway.cs](../../../src/Host/Tools/Mcp/McpGateway.cs) · [McpBindings.cs](../../../src/Host/Tools/Mcp/McpBindings.cs) · [McpServer.cs](../../../src/Host/Tools/Mcp/McpServer.cs) · [ProviderCapabilities.cs](../../../src/Host/Providers/ProviderCapabilities.cs) · [CodexSession.cs](../../../src/Host/Providers/CodexSession.cs) · [AcpSession.cs](../../../src/Host/Providers/AcpSession.cs) · [PiEvents.cs](../../../src/Host/Providers/PiEvents.cs)

Checks · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs)

### T03

**Live exercise** · Injected tools and prompts include server names, counts, descriptions, linking, collaboration, developer and server instructions. The disclosure view distinguishes unattached tools.

On Debian 13 I opened [What the model sees](../../fuju-comparison/additional.md#tools-offered-to-the-active-harness) during a live Claude Code 2.1.346 request. The harness asked four servers for 5, 12, 31 and 1 tools. I matched all 49 names and descriptions and all five instruction texts with the host in both themes. The T02 run checked the provider-specific channels against model input. A controlled ACP process then reported no HTTP MCP support. I found the warning before the first offered tool, 49 descriptions and no server instructions. A separate run used two concurrent thread registrations and replaced the first one. A list request changed only the original registration's status.

**Limits** · The model endpoint returned local responses. A tool list request shows what the harness asked Tcode for. It cannot prove that the harness forwarded every tool to a hosted model.

Implementation · [AgentTools.cs](../../../src/Tcode/AgentTools.cs) · [ToolsPullRequests.cs](../../../src/Tcode/ToolsPullRequests.cs) · [ConversationTraits.cs](../../../src/Tcode/ConversationTraits.cs) · [McpGateway.cs](../../../src/Host/Tools/Mcp/McpGateway.cs) · [McpBindings.cs](../../../src/Host/Tools/Mcp/McpBindings.cs) · [McpServer.cs](../../../src/Host/Tools/Mcp/McpServer.cs)

Checks · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs) · [PullRequestDialogTests.cs](../../../tests/UI/PullRequestDialogTests.cs)

### T04

**Live exercise** · `tcode_control` tailors available tools to role, guide and machine access. Current space policy applies at execution. Write activity supports thread and action filters.

On Debian 13 I paired an iroh space and ran three Claude Code 2.1.346 turns against a local model endpoint. I queried each launch over MCP. The lead had 31 tools. The child had the same tools plus report_result, the researcher plus set_model_guide. Only the researcher could save a guide. The space lead renamed another thread. The change appeared in both histories and once in the filtered activity log. I opened a real terminal, read it, removed terminal access, saw the next read refused, then restored the grant and read the same terminal. No launch changed during that check.

**Limits** · The roles came from staged metadata. Machine tools were absent on this ungrouped host. Grouped access is checked separately.

Implementation · [McpServer.cs](../../../src/Host/Tools/Mcp/McpServer.cs) · [McpBindings.cs](../../../src/Host/Tools/Mcp/McpBindings.cs) · [McpGateway.cs](../../../src/Host/Tools/Mcp/McpGateway.cs) · [ControlTools.cs](../../../src/Host/Tools/Control/ControlTools.cs) · [ControlSettings.cs](../../../src/Host/Tools/Control/ControlSettings.cs)

Checks · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs) · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs)

### T05

**Live exercise** · Project and thread listings expose `list_projects` counts and scratch roots. `list_threads` filters by scope, activity window and state, with cursor paging and optional worktree facts.

On Debian 13 I ran two Claude Code 2.1.346 sessions and called their host over MCP. Four projects included the scratch root and a loose checkout without a thread. I matched active, settled and archived counts. With four equal creation timestamps and a two-row limit I got Berlin, Held, Oslo and Zurich once each. The first page advertised two more results. Git reported the correct two dirty checkouts. The same millisecond was included as a lower bound and excluded as an upper bound. Without worktree facts, those fields were absent. The archived filter returned only Zurich and a malformed cursor was rejected.

**Limits** · The project metadata was staged locally. Claude Code used a local model endpoint.

Implementation · [ControlThreads.cs](../../../src/Host/Tools/Control/ControlThreads.cs) · [ControlSearch.cs](../../../src/Host/Tools/Control/ControlSearch.cs) · [GitProcess.cs](../../../src/Host/SourceControl/GitProcess.cs) · [McpControl.cs](../../../src/Host/Tools/Mcp/McpControl.cs)

Checks · [ControlEvidenceTests.cs](../../../tests/Host/Tools/ControlEvidenceTests.cs)

### T06

**Live exercise** · Thread details from `get_thread` include settlement reasons, queue counts by origin, pending questions and approval choices, terminal IDs and lineage.

On Debian 13 I ran Claude Code 2.1.346 against a local endpoint with a second turn calling Control. I matched the fork parent, terminal ID, question ID, proposed edit, approval ID and the three decision labels to the live host and [Fuju views](../../fuju-comparison/additional.md#questions-and-approvals-reported-by-control). One human and one agent message were queued, one scheduled. I clicked Deny, checked the pending approval disappeared, answered the question and confirmed its removal. I checked the settlement reasons on the active and cancelled turns.

**Limits** · Fork metadata came from the test journal. The model responses were local.

Implementation · [ControlThreads.cs](../../../src/Host/Tools/Control/ControlThreads.cs) · [ConversationRequests.cs](../../../src/Tcode/ConversationRequests.cs) · [ToolsTerminal.cs](../../../src/Tcode/ToolsTerminal.cs)

Checks · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs) · [TerminalDockIntegrationTests.cs](../../../tests/UI/TerminalDockIntegrationTests.cs)

### T07

**Live exercise** · Stored search offers literal `search` with snippets, counts and anchors, excluding reasoning. `outline` summarizes committed turns, headings, files, tools, exits, errors, commits, PRs, markers and forks within budget.

On Debian 13 with two Claude Code 2.1.346 turns on a local model endpoint, I used Control to search an inactive v38 journal of 235 turns and 1,182 rows. The one visible hit for Ötztal Lake led to row 583. The same phrase in reasoning did not appear. A larger search had 469 matches and two disjoint pages of nine. Requesting all segments returned 118 coarse turns and an explicit omission count of 117. Narrowing to turn 115 showed two segments, a heading, files, tool, command exit 7, failure, read marker, commit and pull request. I verified the fork source and manual reopening marker. The target still had no live provider and the record count did not change.

**Limits** · The inactive journal was generated from recorded event shapes. The pull request reference was sample text.

Implementation · [ControlSearch.cs](../../../src/Host/Tools/Control/ControlSearch.cs) · [ControlHistory.cs](../../../src/Host/Tools/Control/ControlHistory.cs) · [ControlOutline.cs](../../../src/Host/Tools/Control/ControlOutline.cs) · [ControlText.cs](../../../src/Host/Tools/Control/ControlText.cs)

Checks · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs) · [ControlEvidenceTests.cs](../../../tests/Host/Tools/ControlEvidenceTests.cs)

### T08

**Live exercise** · Anchored reads support `read` ranges, redaction, quoting and continuation. `search_in_item` searches command or tool output with context. `file_history` returns ordered edits and truncated diff heads.

On Debian 13 I used the running MCP server from the T07 setup. I followed the matching anchor with a bounded read, then paged a stored Unicode command result using a 1,700-byte limit. Forty reads covered 25,163 redacted bytes with adjacent offsets and intact character boundaries. The global search ignored the output. Searching the item found line 351 with lines 349 through 353 quoted. Three changes to one path at turns 85, 115 and 140 included relative and absolute filenames, truncated Unicode diff heads and no changes for a sibling file. A synthetic private marker was masked in snippets, output and diffs.

**Limits** · Claude Code 2.1.346 used a local model endpoint. The target command output and file changes were seeded.

Implementation · [ControlHistory.cs](../../../src/Host/Tools/Control/ControlHistory.cs) · [ControlText.cs](../../../src/Host/Tools/Control/ControlText.cs) · [ControlSearch.cs](../../../src/Host/Tools/Control/ControlSearch.cs)

Checks · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs) · [ControlEvidenceTests.cs](../../../tests/Host/Tools/ControlEvidenceTests.cs)

### T09

**Live exercise** · Review evidence from `review_candidates` includes pending decisions, older or manually unsettled work, linked PR state, coverage and unattributed dirty worktrees.

On Debian 13 I opened two Claude Code 2.1.346 turns against a local model endpoint, then requested a host-wide review. It counted six threads in three projects and reported insufficient evidence for four. The thread held active by hand showed the override. The unclaimed Git modification belonged to Loose ends. Both the file contents and the held thread metadata were identical after the read.

**Limits** · This run used local checkouts. Linked pull request states and the live decision flow are tracked separately.

Implementation · [ControlReview.cs](../../../src/Host/Tools/Control/ControlReview.cs) · [ControlThreads.cs](../../../src/Host/Tools/Control/ControlThreads.cs) · [GitProcess.cs](../../../src/Host/SourceControl/GitProcess.cs)

Checks · [ControlEvidenceTests.cs](../../../tests/Host/Tools/ControlEvidenceTests.cs)

### T10

**Live exercise** · Provider discovery through `list_providers` includes status, capabilities, usage and startable accounts, models and ACP agents under Control grants.

On Debian 13 I asked Claude Code 2.1.346's Control server to list a single allowed model and one of two enabled ACP agents. Status and usage matched the host provider feed, including the local account's unavailable usage. I checked capability flags and model filtering. I added a Claude Code account while the caller remained active. It was invisible and refused until granted. I started ordinary threads on both accounts and OpenCode via ACP and got three completed turns. A second model and the other ACP agent were denied. After revocation, the new account disappeared and another start was refused.

**Limits** · Used isolated homes, a small model catalog and a local model endpoint. There was no paid usage to display.

Implementation · [ControlSettings.cs](../../../src/Host/Tools/Control/ControlSettings.cs) · [ControlOperate.cs](../../../src/Host/Tools/Control/ControlOperate.cs) · [ProfileUsage.cs](../../../src/Host/Providers/ProfileUsage.cs) · [AgentThreads.cs](../../../src/Host/Sessions/AgentThreads.cs)

Checks · [ControlEvidenceTests.cs](../../../tests/Host/Tools/ControlEvidenceTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs) · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs)

### T11

**Live exercise** · Settings reads via `get_settings` filter keys, hide environment values and redact sensitive strings. Display patches via `patch_settings` permit a single display preference.

On Debian 13 with Claude Code 2.1.346 and a local model endpoint, I requested a profile with a dummy environment entry and two display preferences. I saw the entry name but no value. A nonexistent key was refused. I changed theme and diff wrapping in separate tool calls, read back dark and enabled and got a refusal when trying to change remote hosting.

**Limits** · The profile contained only synthetic data.

Implementation · [ControlSettings.cs](../../../src/Host/Tools/Control/ControlSettings.cs) · [ControlText.cs](../../../src/Host/Tools/Control/ControlText.cs) · [McpControl.cs](../../../src/Host/Tools/Mcp/McpControl.cs)

Checks · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs) · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs)

### T12

**Live exercise** · Batch changes via `update_threads` cover settle, unsettle, archive, unarchive, pin, unpin, rename, read state, follow-up, park and keep. Guards and dry runs produce per-change outcomes.

On Debian 13 I held two Claude Code 2.1.346 turns open on a local model endpoint. A four-row preview left the targets untouched. Applying it skipped a busy thread and a stale state guard, settled and unpinned Berlin and renamed Held. The log filtered to Held and rename contained just that write. I then checked the inverse settlement, pin and unpin, unread and read, Follow-up with a note, keep, park, all three switches off, archive and unarchive. The 14 entries for Berlin matched the operations in reverse time order.

**Limits** · These writes targeted isolated, disposable threads on a single host.

Implementation · [ControlOrganize.cs](../../../src/Host/Tools/Control/ControlOrganize.cs) · [ControlTools.cs](../../../src/Host/Tools/Control/ControlTools.cs) · [ControlThreads.cs](../../../src/Host/Tools/Control/ControlThreads.cs)

Checks · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs) · [ControlLifecycleTests.cs](../../../tests/Host/Tools/ControlLifecycleTests.cs)

### T13

**Live exercise** · Self-settlement via `settle_self` records quoted consent for turn end or PR merge or close. A new user message or explicit revocation cancels it.

On Debian 13 I ran four Claude Code 2.1.346 turns concurrently. Control rejected a blank quote and an unlinked review. Three grants waited for the working turns to end, including when I marked one linked review merged and one closed. The host recorded the correct consent once for each. A queued human message withdrew the fourth grant with no self-settlement. In light and dark Fuju windows I [revoked permission](../../fuju-comparison/additional.md#withdrawing-permission-to-settle-a-thread) in the title menu, answered a question and declined an edit. The thread stayed active.

**Limits** · The linked review states came from fixture snapshots. Claude Code used the local model service.

Implementation · [ControlOrganize.cs](../../../src/Host/Tools/Control/ControlOrganize.cs) · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs) · [ChatHeader.cs](../../../src/Tcode/ChatHeader.cs)

Checks · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs)

### T14

**Live exercise** · Starting work via `start_thread` supports ordinary threads, children, attachments, optional worktrees, ACP configuration and collaboration restrictions. Start provenance survives restart.

On Debian 13 I started a Claude Code 2.1.346 team in a temporary Git repository. Four concurrent starts with one request ID produced a single child, one activity entry and one worktree with the committed file. I checked the attachment in the child journal, then restarted the host. Replaying the start returned the existing ID and directory, and retained an unrelated unsent draft. An unlisted model and an unlisted effort were refused. Separately, OpenCode via ACP received the non-default local/express model chosen by Control, confirmed at the model endpoint.

**Limits** · The checkout, note and two model entries were local. The native and ACP adapters started real processes.

Implementation · [ControlOperate.cs](../../../src/Host/Tools/Control/ControlOperate.cs) · [AgentThreads.cs](../../../src/Host/Sessions/AgentThreads.cs) · [SessionSelection.cs](../../../src/Host/Sessions/SessionSelection.cs) · [Collaborations.cs](../../../src/Host/Sessions/Collaborations.cs)

Checks · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs) · [ControlLifecycleTests.cs](../../../tests/Host/Tools/ControlLifecycleTests.cs)

### T15

**Live exercise** · Agent messages via `send_message` queue, steer or schedule text and attachments with a result per target. Child reports reopen for immediate messages.

On Debian 13 I sent text and a file in one Control call to a running Claude Code 2.1.346 turn, an idle conversation, a settled one and an unknown ID. The three deliveries were recorded once as agent messages even after a retry. The settled conversation reopened, the unknown ID was skipped, and all three last-human timestamps were unchanged. A scheduled child follow-up left its report closed. An immediate one reopened it. I also steered one of two running children and checked exactly one acceptance on that child and none on the other.

**Limits** · All agents used a local model service. Scheduled work was inspected before its due time.

Implementation · [ControlOperate.cs](../../../src/Host/Tools/Control/ControlOperate.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs) · [ControlThreads.cs](../../../src/Host/Tools/Control/ControlThreads.cs) · [AgentReports.cs](../../../src/Host/Sessions/AgentReports.cs)

Checks · [ControlLifecycleTests.cs](../../../tests/Host/Tools/ControlLifecycleTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs)

### T16

**Live exercise** · Batch operations via `control_thread` interrupt, retry, compact, change model or options, fork now or at a turn, steer or drop queued items and cancel own children. Recent retry answers have bounded retention.

On Debian 13 I used Claude Code 2.1.346 to fork a two-turn conversation both at turn zero and in full. The two histories contained one and two user messages, respectively. Turn 99 was skipped. Retrying after 198 other keyed batches returned both original IDs and kept one scheduled message. After 201 batches, replay made fresh forks and a second message. Each batch accepted a model and effort, rejected a permission change and rejected cancelling an unrelated thread. With four CLIs running, I dropped one queued message, retried that now stale edit, steered the other, interrupted a third thread and cancelled my own child. Only the steered text reached the service. Codex 0.172.0-alpha.2 retried one overloaded turn, skipped two stale requests and compressed an idle conversation after rejecting compaction while it was running.

**Limits** · The CLIs used local model endpoints. I checked the 200-entry activity limit independently from request deduplication.

Implementation · [ControlOperate.cs](../../../src/Host/Tools/Control/ControlOperate.cs) · [ControlDispatch.cs](../../../src/Host/Tools/Control/ControlDispatch.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs) · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs)

Checks · [ControlLifecycleTests.cs](../../../tests/Host/Tools/ControlLifecycleTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs)

### T17

**Live exercise** · One-shot watches via `notify_when` and `cancel_notify` cover idle, turn completion, input, approval, settlement and PR changes. Persisted targets keep space and machine scope.

On Debian 13, with Claude Code 2.1.346 in a temporary Git project, I registered two targets plus one unknown ID. Control reported two accepted and one skipped. Replaying the same request created one registration. I added a second registration and cancelled it. After restarting the host I triggered four PR-change events for each target. One held callback contained two notices, exactly one for each ID, and the saved watch lost one target at a time until none remained. I also recorded exactly one notice each for input, approval, turn completion, idle and settlement as the conversations in T18 ran.

**Limits** · The PR events were delivered at the host event boundary. See the remote exercises for space and machine routing.

Implementation · [ControlWatches.cs](../../../src/Host/Tools/Control/ControlWatches.cs) · [ControlDispatch.cs](../../../src/Host/Tools/Control/ControlDispatch.cs) · [AgentReports.cs](../../../src/Host/Sessions/AgentReports.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs)

Checks · [ControlLifecycleTests.cs](../../../tests/Host/Tools/ControlLifecycleTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs)

### T18

**Live exercise** · Input and approval replies use `respond_input` for single and multiple answers and `respond_approval` for a lead's own child under the configured approver, with a native choice or cancellation.

On Debian 13 the Claude Code 2.1.346 processes presented one single-question form and one two-question form. I sent stale, incomplete, valid and repeated answers through Control. Only the complete current answers ended the prompts. With two edits pending, an unrelated caller, manual approval mode, an expired ID and an unoffered option each failed with both decisions intact. I chose Deny by ID on one child and cancelled the other. Neither edit reached the filesystem.

**Limits** · The two live edit requests came from separate children. Each was generated by the local model endpoint.

Implementation · [ControlRespond.cs](../../../src/Host/Tools/Control/ControlRespond.cs) · [AgentReports.cs](../../../src/Host/Sessions/AgentReports.cs) · [ClaudeRequests.cs](../../../src/Host/Providers/ClaudeRequests.cs) · [TurnCommands.cs](../../../src/Host/Sessions/TurnCommands.cs)

Checks · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs) · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs)

### T19

**Live exercise** · Child results via `report_result` allow replacement until turn end with a final-message fallback. Model research via `set_model_guide` replaces the assigned model's collaboration guide.

On Debian 13 with Claude Code 2.1.346, I replaced a pending report before the end of a turn. The lead received only Final at 13, then a separate correction, and the failed child reported the error. The silent child produced one reminder and one marked fallback, retained on restart and delivered once. A separate Claude Code research turn submitted a model guide over MCP. It changed only the chosen profile and model, appeared with the mandate and effort in the next lead prompt and survived reload.

**Limits** · Used local model responses, including an explicit HTTP error, and temporary accounts.

Implementation · [ControlSettings.cs](../../../src/Host/Tools/Control/ControlSettings.cs) · [ControlRespond.cs](../../../src/Host/Tools/Control/ControlRespond.cs) · [AgentReports.cs](../../../src/Host/Sessions/AgentReports.cs) · [Collaborations.cs](../../../src/Host/Sessions/Collaborations.cs)

Checks · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs)

### T20

**Live exercise** · Project placement uses `create_project` to reuse an absolute directory and `move_thread` for root or relative working directories, native moves or handoff, deferred self-moves and busy or worktree refusals.

On Debian 13 with Claude Code 2.1.346, registering one Git folder twice returned a single project with created true then false. Control rejected a relative project root, a caller-selected absolute working directory, a path outside the project, another running thread and its dedicated worktree. Moving the caller updated its projected directory immediately and kept the current launch. At the next turn I inspected the CLI request for the new subdirectory and both sides of the prior exchange. I moved a second thread to the project root, reopened the host and verified both directories and a further request. P11 and L05 cover native moves.

**Limits** · Claude Code used a local model endpoint. Its move requires a handoff.

Implementation · [ControlOperate.cs](../../../src/Host/Tools/Control/ControlOperate.cs) · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs)

Checks · [ControlSessionTests.cs](../../../tests/Host/Sessions/ControlSessionTests.cs) · [ThreadManagementTests.cs](../../../tests/Host/Sessions/ThreadManagementTests.cs)

### T21

**Live exercise** · Destructive operations include `delete_threads` with descendant preview and optional unshared worktree removal, and `rewind` with provider-offered file and conversation scopes and partial outcomes.

On Debian 13, Claude Code 2.1.346 ran two children in dedicated Git worktrees. I opened a separate draft in one. A dry run reported the parent and two descendants, leaving both directories intact. Applying removed exactly those three threads and the private checkout. The caller, unrelated draft, shared checkout and original project survived. Both calls skipped the caller and an unknown ID. After authorizing a real Write, I invoked rewind via MCP from a second thread. The idle run removed the file, cut conversation history and appended a rewind record. During inference the provider reverted the file but could not cut its changed conversation. Control returned partial and the host retained the event.

**Limits** · Disposable local Git repository, isolated model endpoint. See L32–L33 for peer delivery and provider history.

Implementation · [ControlOrganize.cs](../../../src/Host/Tools/Control/ControlOrganize.cs) · [ControlRespond.cs](../../../src/Host/Tools/Control/ControlRespond.cs) · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs) · [SessionRewind.cs](../../../src/Host/Sessions/SessionRewind.cs)

Checks · [ControlLifecycleTests.cs](../../../tests/Host/Tools/ControlLifecycleTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs)

### T22

**Live exercise** · Checkout queries via `get_git` return status, diff or branches. Checkout writes via `git` cover branch checkout, commit, pull, push, combined commit and push, publication and worktree merge.

On Debian 13 two Claude Code 2.1.346 callers shared an isolated checkout with a third idle thread, a private bare remote and a second clone. Checkout was refused both during inference and independently on a dirty idle thread. I matched the branches, status and patch to Git, committed and pushed, switched twice, then pulled a change made at the other clone. An uncommitted child checkout could not merge. Its first commit merged at the expected revision, publication created the upstream and a subsequent push advanced only that branch. I compared the remote and local commit IDs and the merged file.

**Limits** · Local model and disposable remote. Authentication to a production forge was outside this run.

Implementation · [ControlGit.cs](../../../src/Host/Tools/Control/ControlGit.cs) · [ControlGit.cs](../../../src/Host/SourceControl/ControlGit.cs) · [GitActions.cs](../../../src/Host/SourceControl/GitActions.cs) · [GitStatus.cs](../../../src/Host/SourceControl/GitStatus.cs) · [GitDiff.cs](../../../src/Host/SourceControl/GitDiff.cs)

Checks · [ControlEvidenceTests.cs](../../../tests/Host/Tools/ControlEvidenceTests.cs)

### T23

**Live exercise** · Stored PR reads via `get_pull_request` show last checks and reviews. Targeted operations via `pull_request` support link, unlink, watch, unwatch, refresh, comment, reply and resolve.

On Debian 13 I started two Claude Code 2.1.346 turns against a local model and used Control to link a review from Gitea 28.4.0 to the second thread. After I changed a check at the server, get_pull_request retained the identical pending snapshot. Refresh returned passing. I started and stopped the watch, posted an issue comment and replied to and resolved line thread 26. A separate API read returned comment 28, reply 29 and the resolver on the original thread. Unlinking removed it from the target. The caller never carried the link.

**Limits** · Private local test forge only. Gitea rolls up check state but did not provide a review decision on this PR.

Implementation · [ControlGit.cs](../../../src/Host/Tools/Control/ControlGit.cs) · [PullCommands.cs](../../../src/Host/SourceControl/PullCommands.cs) · [PullSync.cs](../../../src/Host/SourceControl/PullSync.cs) · [ForgejoActions.cs](../../../src/Host/SourceControl/Forges/ForgejoActions.cs)

Checks · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs) · [ForgejoReviewTests.cs](../../../tests/Host/SourceControl/ForgejoReviewTests.cs)

### T24

**Live exercise** · Shell actions via `terminal` open asynchronously, write input and close by owning thread. Screen reads via `read_terminal` include truncation and exit state.

On Debian 13 I used a paired iroh space client and two Claude Code 2.1.346 turns. I opened two real shells, read their IDs from get_thread and used the in-scope one to print 400 lines, a distinct final marker and exit with status 7. The terminal snapshot retained the marker, reported omitted scrollback and the exit code, and no longer included the first line. Reads and closes outside the space, closing under another owner, writing after exit and reading after close all failed.

**Limits** · Real local Linux shell and agent CLIs with a local model endpoint. Other platform PTYs are covered separately.

Implementation · [ControlOperate.cs](../../../src/Host/Tools/Control/ControlOperate.cs) · [ControlReview.cs](../../../src/Host/Tools/Control/ControlReview.cs) · [ControlThreads.cs](../../../src/Host/Tools/Control/ControlThreads.cs) · [TerminalWorkspaces.cs](../../../src/Host/Tools/Terminals/TerminalWorkspaces.cs)

Checks · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs)

### T25

**Live exercise** · Machine discovery and starts use `list_machines` and `start_thread_on_machine` with live readiness, version, local grants on the target, a returned link and optional child reporting. Files stay on their machine.

On Debian 13 I paired two independent application hosts over iroh and ran Claude Code 2.1.346 with a local model. I verified live, offline and live states and version agreement, listed the destination project and provider, and confirmed it rejected starts with incoming Control disabled. Re-enabling it and sending one start twice returned the same machine-qualified link. I checked that the sole remote child and its CLI request used the destination directory. Only a reference lived on the lead host. While the lead was busy its report was pending. Once the lead accepted it, the originating host cleared the pending report.

**Limits** · Loopback transport, separate host databases. R33–R37 cover a different protocol version, offline delivery, local grants and child control.

Implementation · [ControlDispatch.cs](../../../src/Host/Tools/Control/ControlDispatch.cs) · [MachineControl.cs](../../../src/Host/Remote/MachineControl.cs) · [MachineCallbacks.cs](../../../src/Host/Remote/MachineCallbacks.cs) · [AgentReports.cs](../../../src/Host/Sessions/AgentReports.cs)

Checks · [MachineDeliveryTests.cs](../../../tests/Host/Tools/MachineDeliveryTests.cs) · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs)

### T26

**Live exercise** · `tcode_pull_requests` resolves forge targets by URL or repository and number. Current-thread tools include idempotent `link_pull_request`, persistent layer suppression via `unlink_pull_request` and stored source, state and stack order via `list_thread_pull_requests`.

On Debian 13 a running Claude Code 2.1.346 session linked the top of a two-PR Gitea 28.4.0 chain by repository, then its base by URL. Repeating each with the opposite form returned alreadyLinked. The stored list ordered them 1 then 2 with source agent. Removing the top left one layer. Relinking restored the original order. After reopening without forge credentials, the list still returned both open layers. A further removal survived a second shutdown and reopen.

**Limits** · The live chain used Gitea branch ancestry. The native GitHub stack and dismissed-layer rediscovery case uses a stored payload in the MCP suite.

Implementation · [ThreadPullRequests.cs](../../../src/Host/Tools/Mcp/ThreadPullRequests.cs) · [PullRequestLinks.cs](../../../src/Host/SourceControl/PullRequestLinks.cs) · [PullSync.cs](../../../src/Host/SourceControl/PullSync.cs)

Checks · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs) · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs)

### T27

**Live exercise** · Watch tools let `watch_pull_request` link an open PR and `unwatch_pull_request` retain the link. The parent owns monitoring. New reviews, comments, check failures, required passes, conflicts and final closure or merge wake the thread.

On Debian 13 I started Claude Code 2.1.346 with a local model service, a parent and a child, and a private Gitea 28.4.0 pull request. Only the parent could start a watch. That action linked the PR. Older comments stayed quiet. New comments and a review arrived together, a failed check and its recovery woke the lead, and closing the PR sent one final notice. Unwatch and closure both kept the link.

**Limits** · Gitea supplied no required flag or definite conflict. I ran separate required and optional checks in the host suite and used Git 2.56.1 to create, resolve and reintroduce a real content conflict. Passing those results through a controlled GitLab response produced one notice for each new conflict, none on unchanged polls and one terminal notice after merge. I did not connect to a live GitLab instance.

Implementation · [ThreadPullRequests.cs](../../../src/Host/Tools/Mcp/ThreadPullRequests.cs) · [PullRequestWatches.cs](../../../src/Host/SourceControl/PullRequestWatches.cs) · [WatchReport.cs](../../../src/Host/SourceControl/Forges/WatchReport.cs) · [PullSync.cs](../../../src/Host/SourceControl/PullSync.cs) · [GitLabReads.cs](../../../src/Host/SourceControl/Forges/GitLabReads.cs)

Checks · [StackAndWatchTests.cs](../../../tests/Host/SourceControl/StackAndWatchTests.cs) · [GitLabReviewTests.cs](../../../tests/Host/SourceControl/GitLabReviewTests.cs) · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs)

### T28

**Live exercise** · Watch lifecycle keeps a paused baseline and catches up immediately on resume. Normal checks run every two minutes. Settlement, archive or eight consecutive read failures end monitoring. Rate limits defer it.

On Debian 13 with Claude Code 2.1.346 and a private Gitea 28.4.0, I paused monitoring, posted one comment and one review and refreshed. The baseline was unchanged. Resume delivered both in one callback without replaying older comments. Before the timing fix a watch fired at 59 seconds. Afterwards the stored status changed at 59 and 179 seconds and notifications arrived at 119 and 240 seconds. Unwatch, settlement and archive each stopped monitoring and retained the link. Against a missing local PR I interleaved seven failed watch reads with status-only passes and a paused pass. The eighth failed watch read produced just one final message, removed the watch and kept the link.

**Limits** · The four-minute run used the normal scheduler. For the repeated missing-PR case I invoked the production sweeps directly to count them. The local server imposed no rate limit.

Implementation · [PullRequestWatches.cs](../../../src/Host/SourceControl/PullRequestWatches.cs) · [PullSync.cs](../../../src/Host/SourceControl/PullSync.cs) · [WatchReport.cs](../../../src/Host/SourceControl/Forges/WatchReport.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs) · [ThreadLifetime.cs](../../../src/Host/Sessions/ThreadLifetime.cs)

Checks · [ReviewIntegrationTests.cs](../../../tests/Host/SourceControl/ReviewIntegrationTests.cs) · [PullRequestLinkTests.cs](../../../tests/Host/SourceControl/PullRequestLinkTests.cs) · [StackAndWatchTests.cs](../../../tests/Host/SourceControl/StackAndWatchTests.cs)

### T29

**Live exercise** · `tcode_visualize` offers `visualize` through the tool service in Control settings. A named static HTML, CSS and inline SVG page uses theme variables. Blank titles fail, scripts produce a warning and external resources stay unloaded.

On Debian 13 I mounted a Fuju client against a local Tcode host and then an independently paired iroh space client. In each I called the live Visualize MCP endpoint, confirmed blank-title rejection and a script warning, and inspected a bar chart at 1350 and 410 points in light and dark themes. Only the explicitly named face drew values before the fix. After registering the bundled SVG fallback, the unqualified and generic sans-serif labels also drew. No request reached the loopback listener for the linked script or image. Turning Visualize off refused the outstanding tool and removed it from the next offer.

**Limits** · MCP client drove the calls directly. The narrow capture is a resized Linux viewport. See the gallery for native CLI tool calls.

Implementation · [StaticVisual.cs](../../../src/Host/Tools/Mcp/StaticVisual.cs) · [McpVisualize.cs](../../../src/Host/Tools/Mcp/McpVisualize.cs) · [ConversationVisual.cs](../../../src/Tcode/ConversationVisual.cs) · [SettingsControl.cs](../../../src/Tcode/SettingsControl.cs)

Checks · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs) · [VisualCardTests.cs](../../../tests/UI/VisualCardTests.cs)

### T30

**Live exercise** · Inline content takes precedence over an absolute regular file. UTF-8 input is bounded to 512 KiB. The result omits page content. Clients read the host file and show loading, failure or Copy HTML.

On Debian 13, local and paired iroh-space Fuju windows opened an inline chart and a separate page read from the host. Copy HTML returned each original string exactly. With an oversized host file and valid inline content in one request, the chart won. The result named it and omitted its body. Relative paths, invalid UTF-8 and a 524,289-byte file were refused. Moving the other file and navigating away and back showed a file error instead of stale content.

**Limits** · Independent profiles on one Linux machine, in-process test clipboards and real MCP HTTP and iroh transport.

Implementation · [StaticVisual.cs](../../../src/Host/Tools/Mcp/StaticVisual.cs) · [ConversationVisual.cs](../../../src/Tcode/ConversationVisual.cs)

Checks · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs) · [VisualCardTests.cs](../../../tests/UI/VisualCardTests.cs)

### T36

**Live exercise** · `tcode_preview` routes a thread's calls to one renderer, favoring an on-host client then recency. Disconnect and Show here release or transfer rendering with tab URLs and canvas.

On Debian 13 x64, I ran two Tcode processes against one host, first over local pipes and then using a fresh iroh invitation and another profile. With neither running the host refused preview. The first open expanded the panel, and Show here transferred the URL and a 368 × 412 canvas mid-wait. The host retired the old wait. The paired window rendered the original title and dimensions. On normal exit the host rejected a pending wait within 139 ms and reclaimed the page within 141 ms. After an abrupt kill the transport detected the loss in 33.6 seconds. A real MCP client and desktop also preserved a second tab across replacement and resize.

**Limits** · Linux WebKit on the same physical host. The two-tab MCP case used a controlled second renderer. No cross-platform handoff claim.

Implementation · [PreviewBroker.cs](../../../src/Host/Tools/Preview/PreviewBroker.cs) · [ToolsPreviewRenderer.cs](../../../src/Tcode/ToolsPreviewRenderer.cs) · [ToolsPreviewViewport.cs](../../../src/Tcode/ToolsPreviewViewport.cs) · [ToolsPreviewPage.cs](../../../src/Tcode/ToolsPreviewPage.cs)

Checks · [PreviewTests.cs](../../../tests/Host/Tools/PreviewTests.cs) · [NativePreviewRendererTests.cs](../../../tests/UI/NativePreviewRendererTests.cs)

### T37

**Live exercise** · Navigation tools include `preview_open`, `preview_navigate`, `preview_status` and `preview_evaluate`. Browser settings gate access, home URL and evaluation. Status includes URL, title, loading, platform failures and engine or script console messages.

Opened the configured timetable without opening the panel by hand. Status showed one page error and one warning. Disabled evaluation, restored it, disabled the browser and confirmed the gate. A reserved closed loopback port produced load_error and navigating back to the timetable cleared it.

**Limits** · Debian X11 WebKitGTK. No live WebView2, Android or Apple engine in this check.

Implementation · [ToolsPreviewRenderer.cs](../../../src/Tcode/ToolsPreviewRenderer.cs) · [ToolsPreviewScript.cs](../../../src/Tcode/ToolsPreviewScript.cs) · [PreviewNavigation.cs](../../../src/Tcode/PreviewNavigation.cs)

Checks · [PreviewTests.cs](../../../tests/Host/Tools/PreviewTests.cs) · [NativePreviewRendererTests.cs](../../../tests/UI/NativePreviewRendererTests.cs) · [PreviewAddressTests.cs](../../../tests/UI/PreviewAddressTests.cs)

### T41

**Live exercise** · A document outline via `preview_snapshot` includes element state, values, same-origin frames and open shadow roots. Status reports the renderer and intervening user input until a successful snapshot.

In the Linux WebKit window, an agent snapshot exposed the Station field, an Apply button, a button in a same-origin iframe and a Platform map button in an open shadow root. I acted on both nested references, clicked inside the native view and queried status. Input invalidated the old reference, refreshing cleared the input flag, and a redirect invalidated that document's reference. During handoff the host retired the old renderer's waiter. Separately a controlled delayed snapshot exercised pending input.

**Limits** · Debian 13 x64. Real X11 input, controlled timing of the late reply in the host test.

Implementation · [PreviewDocument.cs](../../../src/Tcode/PreviewDocument.cs) · [PreviewOutline.cs](../../../src/Tcode/PreviewOutline.cs) · [PreviewBroker.cs](../../../src/Host/Tools/Preview/PreviewBroker.cs) · [ToolsPreviewScript.cs](../../../src/Tcode/ToolsPreviewScript.cs)

Checks · [PreviewTests.cs](../../../tests/Host/Tools/PreviewTests.cs) · [NativePreviewTests.cs](../../../tests/UI/NativePreviewTests.cs) · [NativePreviewRendererTests.cs](../../../tests/UI/NativePreviewRendererTests.cs)

### T42

**Live exercise** · Field actions via `preview_click` and `preview_type` accept an element reference or first CSS match. Keyboard and scrolling via `preview_press` and `preview_scroll` support modifiers, the viewport and nested containers.

In a running Linux desktop I filled the same form with 京都 by reference and 東京 by selector. Clicks through the opposite locator submitted each value. Control+Enter changed the title via the page's event handler. The inner scroller reported 87 px horizontally and 54 px vertically. The top-level page then reported 333 px of vertical scroll and returned to the top.

**Limits** · Debian 13, X11 WebKit. Host preview requests exercised the live renderer. No physical mobile keyboard.

Implementation · [PreviewDocument.cs](../../../src/Tcode/PreviewDocument.cs) · [PreviewRequests.cs](../../../src/Host/Tools/Preview/PreviewRequests.cs) · [ToolsPreviewScript.cs](../../../src/Tcode/ToolsPreviewScript.cs)

Checks · [NativePreviewTests.cs](../../../tests/UI/NativePreviewTests.cs) · [PreviewTests.cs](../../../tests/Host/Tools/PreviewTests.cs)

### T43

**Live exercise** · Navigation-aware waits via `preview_wait_for` combine selector, document text and URL conditions with a default 15-second timeout and early load failure.

Waited through a directory redirect and a 650 ms delayed element using text, URL and selector together. Checked short expiry and cancellation. Connection refusal completed with a reason in 82 ms on the observed run and the following status reported it again.

**Limits** · Linux WebKitGTK. No wall clock promise across platforms.

Implementation · [PreviewDocument.cs](../../../src/Tcode/PreviewDocument.cs) · [ToolsPreviewScript.cs](../../../src/Tcode/ToolsPreviewScript.cs) · [PreviewNavigation.cs](../../../src/Tcode/PreviewNavigation.cs)

Checks · [PreviewTests.cs](../../../tests/Host/Tools/PreviewTests.cs) · [NativePreviewRendererTests.cs](../../../tests/UI/NativePreviewRendererTests.cs)

### T44

**Live exercise** · Canvas sizing via `preview_resize` supports fill, fixed dimensions or ten named device presets, with portrait and landscape orientation.

Measured the WebKit viewport on the first reply for all ten presets in both orientations within a 542 × 802 panel. Checked a 357 × 490 custom size, incompatible arguments and returning to fill. Switching between two live threads restored different URLs at 326 × 455 and 422 × 371. A hidden status query left the selected thread alone.

**Limits** · X11 at default scale. Larger requests clamp to the panel. Other displays remain unmeasured.

Implementation · [PreviewRequests.cs](../../../src/Host/Tools/Preview/PreviewRequests.cs) · [ToolsPreviewScript.cs](../../../src/Tcode/ToolsPreviewScript.cs) · [ToolsPreviewPage.cs](../../../src/Tcode/ToolsPreviewPage.cs)

Checks · [PreviewTests.cs](../../../tests/Host/Tools/PreviewTests.cs) · [NativePreviewRendererTests.cs](../../../tests/UI/NativePreviewRendererTests.cs)

### T45

**Live exercise** · PNG capture via `preview_screenshot` accepts viewport, element or full page. Apple WebKit and Android limit capture to visible content. WebView2 and WebKitGTK support full documents.

A running WebKitGTK renderer returned PNG files measuring 542 × 802 for the viewport, 121 × 42 for the selected button and 542 × 1825 for the complete page.

**Limits** · One X11 scale. Clipped selections, mixed scale factors and the other platform capture paths still need comparison.

Implementation · [PreviewDocument.cs](../../../src/Tcode/PreviewDocument.cs) · [ToolsPreviewScript.cs](../../../src/Tcode/ToolsPreviewScript.cs) · [ToolsPreviewLinuxScript.cs](../../../src/Tcode/ToolsPreviewLinuxScript.cs)

Checks · [PreviewTests.cs](../../../tests/Host/Tools/PreviewTests.cs) · [NativePreviewTests.cs](../../../tests/UI/NativePreviewTests.cs)

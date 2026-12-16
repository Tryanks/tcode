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

# Providers and harnesses

[Original behavior and acceptance steps](../providers-map.md) · [Environments and status definitions](README.md) · [Gallery](../../fuju-comparison/README.md)

### P01

**Live exercise** · Seven native adapters plus generic ACP dispatch by harness and check the working directory.

Started the production adapters in disposable directories. Codex, Claude Code, pi, Grok and native OpenCode accepted two prompts, continued the same session after reopen and forked independently. Antigravity and generic OpenCode ACP continued at prompt three. Antigravity also started an independent conversation with relayed history. The driver rejected a nonexistent directory before launching each of these seven routes.

**Limits** · Cursor requires a signed-in account for the equivalent live conversation and resume checks.

Implementation · [ProviderModule.cs](../../../src/Host/Providers/ProviderModule.cs) · [HarnessProfiles.cs](../../../src/Host/Providers/HarnessProfiles.cs) · [CodexSession.cs](../../../src/Host/Providers/CodexSession.cs) · [ClaudeSession.cs](../../../src/Host/Providers/ClaudeSession.cs) · [PiSession.cs](../../../src/Host/Providers/PiSession.cs) · [OpenCodeSession.cs](../../../src/Host/Providers/OpenCodeSession.cs) · [CursorSession.cs](../../../src/Host/Providers/CursorSession.cs) · [GrokSession.cs](../../../src/Host/Providers/GrokSession.cs) · [AntigravitySession.cs](../../../src/Host/Providers/AntigravitySession.cs) · [AcpSession.cs](../../../src/Host/Providers/AcpSession.cs)

Checks · [ProviderModuleTests.cs](../../../tests/Host/Providers/ProviderModuleTests.cs) · [NativeContractTests.cs](../../../tests/Host/Providers/NativeContractTests.cs) · [AcpTests.cs](../../../tests/Host/Providers/AcpTests.cs)

### P02

**Live exercise** · Execution admission binds the profile and launch changes affect its sessions.

With two independent Claude homes changed the built-in binary from 2.1.346 to 2.1.269 during a pending Write. Rejected that request once, verified the file was absent and checked admission on the obsolete binding. The next requests from the other account and the changed account reported 2.1.346 and 2.1.269 respectively. Repeated in a second disposable project.

Implementation · [HarnessProfiles.cs](../../../src/Host/Providers/HarnessProfiles.cs) · [ProviderModule.cs](../../../src/Host/Providers/ProviderModule.cs) · [ProviderSession.cs](../../../src/Host/Providers/ProviderSession.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs)

Checks · [ProviderModuleTests.cs](../../../tests/Host/Providers/ProviderModuleTests.cs) · [ProfileTests.cs](../../../tests/Host/Providers/ProfileTests.cs) · [SessionSelectionTests.cs](../../../tests/Host/Sessions/SessionSelectionTests.cs)

### P03

**Live exercise** · Commands and events carry delivery, turn, item, parent and request IDs through acceptance, streaming, retries, decisions, completion and errors.

Counted 26 accepted deliveries, starts and completions on the seven conversation runs in P01, with 43 deltas. Checked parent IDs on separate Claude and OpenCode child calls. Two real Codex command prompts arrived as 0 and 1, resolved as 1 and 0, and each executed once. An interrupt withdrew the live ACP questionnaire by its original ID. Tested reconnect and ID replay separately.

**Limits** · The nested requests completed in these runs. Nested interruption and upstream retry timing used controlled events.

Implementation · [ProviderSession.cs](../../../src/Host/Providers/ProviderSession.cs) · [CodexEvents.cs](../../../src/Host/Providers/CodexEvents.cs) · [ClaudeChildren.cs](../../../src/Host/Providers/ClaudeChildren.cs) · [AcpEvents.cs](../../../src/Host/Providers/AcpEvents.cs) · [SessionEvents.cs](../../../src/Host/Sessions/SessionEvents.cs)

Checks · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs) · [AgentLifecycleTests.cs](../../../tests/Host/Sessions/AgentLifecycleTests.cs) · [AcpFormTests.cs](../../../tests/Host/Providers/AcpFormTests.cs)

### P04

**Live exercise** · Tool content includes text, structured results and images. Session events distinguish selected and served models, deltas, file change completeness, context, compaction and usage.

Read through line 1,400 of a real Codex command and compared the file creation diff to times.md. The same CLI called the host Visualize server and returned a structured Transit result. Compared PNG payloads before and after transport through three adapters. Replayed main’s Codex usage record and got 12 current and 123 cumulative tokens, with no extra per-turn count. Exercised actual compaction routes with a local responder.

**Limits** · Served-model fallback and mixed image and text tool results also use recorded and constructed events.

Implementation · [ProviderContent.cs](../../../src/Host/Providers/ProviderContent.cs) · [ProviderImages.cs](../../../src/Host/Providers/ProviderImages.cs) · [CodexItems.cs](../../../src/Host/Providers/CodexItems.cs) · [CodexEvents.cs](../../../src/Host/Providers/CodexEvents.cs) · [OpenCodeTools.cs](../../../src/Host/Providers/OpenCodeTools.cs)

Checks · [CodexItemTests.cs](../../../tests/Host/Providers/CodexItemTests.cs) · [NativeContractTests.cs](../../../tests/Host/Providers/NativeContractTests.cs) · [PiContractTests.cs](../../../tests/Host/Providers/PiContractTests.cs) · [OpenCodeTests.cs](../../../tests/Host/Providers/OpenCodeTests.cs)

### P05

**Live exercise** · Stop while preparing, interrupt and forced teardown have distinct effects on the provider process tree.

Cancelled a real Codex startup while initialization was pending. Withheld a local response and interrupted Codex, Claude Code, pi, Grok, Antigravity, OpenCode and OpenCode ACP independently. On seven fresh runs forced closure while the responder was blocked. Verified clean launches after these stops and the per-process and aggregate stop paths in P13.

**Limits** · Process-tree termination on every supported OS and all account-gated providers remains unverified.

Implementation · [ProviderModule.cs](../../../src/Host/Providers/ProviderModule.cs) · [HarnessProcess.cs](../../../src/Host/Providers/HarnessProcess.cs) · [ProviderSession.cs](../../../src/Host/Providers/ProviderSession.cs) · [JsonPipe.cs](../../../src/Host/Providers/JsonPipe.cs) · [TurnCommands.cs](../../../src/Host/Sessions/TurnCommands.cs)

Checks · [ProviderModuleTests.cs](../../../tests/Host/Providers/ProviderModuleTests.cs) · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs) · [NativeContractTests.cs](../../../tests/Host/Providers/NativeContractTests.cs)

### P06

**Live exercise** · Provider capabilities govern controls, confirmation, attachment of tools and the session, developer or per-prompt channel for instructions.

Used one itinerary instruction as a marker. Found it in the outgoing requests of the six native CLI routes in P01. Generic OpenCode ACP omitted the marker without tools and included it after attachment. Inspected four advertised MCP servers, then invoked Visualize. Saw the same chart once through Antigravity, Grok, Codex, OpenCode and generic ACP. Matched service tier and reasoning updates to three Codex request bodies and inspected OpenCode mode changes.

**Limits** · Cursor uses a signed-out probe and replayed cases.

Implementation · [ProviderCapabilities.cs](../../../src/Host/Providers/ProviderCapabilities.cs) · [ProviderSession.cs](../../../src/Host/Providers/ProviderSession.cs) · [CodexSession.cs](../../../src/Host/Providers/CodexSession.cs) · [ClaudeSession.cs](../../../src/Host/Providers/ClaudeSession.cs) · [PiSession.cs](../../../src/Host/Providers/PiSession.cs) · [AcpSession.cs](../../../src/Host/Providers/AcpSession.cs) · [McpServer.cs](../../../src/Host/Tools/Mcp/McpServer.cs)

Checks · [NativeContractTests.cs](../../../tests/Host/Providers/NativeContractTests.cs) · [AcpTests.cs](../../../tests/Host/Providers/AcpTests.cs) · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs) · [HarnessPagesTests.cs](../../../tests/UI/HarnessPagesTests.cs)

### P07

**Live exercise** · Claude Code uses stream-json and incremental replies, with steering, permission mode, effort, fast mode, compaction and goal controls.

Claude Code 2.1.346 streamed two text fragments per reply. Held an HTTP response and sent a steer. The next request contained the additional instruction once, including when the original result preceded the queued message. Switched default → plan → default. The Opus 4.6 requests changed effort from low to high. Requested fast mode and read back the CLI's effective state. Compacted, resumed, then in a separate thread set an active goal and cleared it.

**Limits** · The CLI reported fast mode off with this local endpoint. A goal run reported a stop hook warning. No paid inference or autonomous multi-hour goal was exercised.

Implementation · [ClaudeSession.cs](../../../src/Host/Providers/ClaudeSession.cs) · [ClaudeEvents.cs](../../../src/Host/Providers/ClaudeEvents.cs) · [ClaudeTasks.cs](../../../src/Host/Providers/ClaudeTasks.cs)

Checks · [ClaudeEventTests.cs](../../../tests/Host/Providers/ClaudeEventTests.cs) · [NativeContractTests.cs](../../../tests/Host/Providers/NativeContractTests.cs)

### P08

**Live exercise** · Claude routes tool approval, user questions, elicitation and worktree hooks and background tasks with individual stop and move-to-background controls.

Answered “West” through AskUserQuestion and saw it in the next request. Approved writing supplies.md in one project and denied it in another. Answered EnterWorktree with a prepared directory and received session_moved. Moved a foreground sleep into the background and stopped it by task ID. The count returned to zero. A real general-purpose child produced a parent-scoped user message and reply, followed by its summary.

**Limits** · The hook returned a prepared directory. Git checkout creation is exercised separately. Typed elicitation and concurrent task cases used controlled requests.

Implementation · [ClaudeRequests.cs](../../../src/Host/Providers/ClaudeRequests.cs) · [ClaudeSession.cs](../../../src/Host/Providers/ClaudeSession.cs) · [ClaudeChildren.cs](../../../src/Host/Providers/ClaudeChildren.cs) · [ClaudeTasks.cs](../../../src/Host/Providers/ClaudeTasks.cs)

Checks · [ProviderFormTests.cs](../../../tests/Host/Providers/ProviderFormTests.cs) · [ClaudeEventTests.cs](../../../tests/Host/Providers/ClaudeEventTests.cs)

### P09

**Live exercise** · Claude supports fork and rewind, file preview, conversation rewind to a steer and account transfer.

On a three-message thread forked before #2. The actual next request contained #1 and #4 only. Previewed the new supplies.md file and restored its absence. Rolled back to a steer and confirmed the original prompt remained without the steered text. Reopened a two-message thread under a second isolated account. The same native ID existed in both homes and the new request included both earlier messages.

**Limits** · The two homes used one loopback service. No external account or subscription was transferred.

Implementation · [ClaudeSession.cs](../../../src/Host/Providers/ClaudeSession.cs) · [ClaudeEvents.cs](../../../src/Host/Providers/ClaudeEvents.cs) · [AccountFiles.cs](../../../src/Host/Providers/AccountFiles.cs) · [SessionRewind.cs](../../../src/Host/Sessions/SessionRewind.cs)

Checks · [ClaudeEventTests.cs](../../../tests/Host/Providers/ClaudeEventTests.cs) · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs) · [ProviderModuleTests.cs](../../../tests/Host/Providers/ProviderModuleTests.cs)

### P10

**Live exercise** · Claude's versioned model manifest supplies context and effort options and supports cached refresh.

Fetched the upstream 12 December manifest, disabled network refresh and queried the host with Claude Code 2.1.269 and 2.1.346. They offered 10 and 14 models. The newer CLI added Opus 5.5, Sonnet 5.5, Fable 5.2 and Haiku 5.5. Selected the 1M setting on Opus 4.6 and observed low then high effort in the model requests. Reproduced stale-cache precedence, source selection and duplicate rows before the fix.

**Limits** · A selected window is a requested setting. This CLI reported 200k on the test endpoint. Conditional responses from the two manifest sources were tested with a local HTTP handler.

Implementation · [ClaudeModels.cs](../../../src/Host/Providers/ClaudeModels.cs) · [ClaudeModels.json](../../../src/Host/Providers/ClaudeModels.json) · [CatalogRefresh.cs](../../../src/Host/Providers/CatalogRefresh.cs)

Checks · [ClaudeManifestTests.cs](../../../tests/Host/Providers/ClaudeManifestTests.cs) · [NativeContractTests.cs](../../../tests/Host/Providers/NativeContractTests.cs) · [CatalogRefreshTests.cs](../../../tests/Host/Providers/CatalogRefreshTests.cs)

### P11

**Live exercise** · Codex app-server threads open, resume and fork. Turn commands include retry, steer, move, compact and live goals with pause. Rollback affects conversation only.

With the installed app-server opened, resumed and forked a thread, steered a blocked response and compacted a separate thread. Staged a local file between turns, rolled back #2 and moved the thread. The next model request used the new directory, included #1 and #3, omitted #2 and the file stayed intact. Checked goal receipts for paused, active, paused, cleared.

**Limits** · The file in this rollback was created by the driver. Retry semantics used controlled failures.

Implementation · [CodexSession.cs](../../../src/Host/Providers/CodexSession.cs) · [CodexEvents.cs](../../../src/Host/Providers/CodexEvents.cs) · [CodexApi.cs](../../../src/Host/Providers/CodexApi.cs) · [SessionForks.cs](../../../src/Host/Sessions/SessionForks.cs) · [SessionRewind.cs](../../../src/Host/Sessions/SessionRewind.cs)

Checks · [NativeContractTests.cs](../../../tests/Host/Providers/NativeContractTests.cs) · [CodexItemTests.cs](../../../tests/Host/Providers/CodexItemTests.cs) · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs)

### P12

**Live exercise** · Codex exposes model, reasoning and service tier, permission profiles and skills, developer context and native computer use.

Used the real gpt-6.2-sol catalog entry with a local endpoint. The three requests had medium priority, high priority from a one-turn override and low default. The echoed selections matched. Loaded a disposable trip-operator skill through the CLI, found its unique rail manifest in the developer context, read a file in read-only mode, and checked the native computer-use capability suppresses the duplicate server.

**Limits** · No native Codex computer-use plugin was connected for a live desktop operation.

Implementation · [CodexSession.cs](../../../src/Host/Providers/CodexSession.cs) · [CodexApi.cs](../../../src/Host/Providers/CodexApi.cs) · [CodexModels.cs](../../../src/Host/Providers/CodexModels.cs) · [ProviderCapabilities.cs](../../../src/Host/Providers/ProviderCapabilities.cs) · [SettingsHarnessPages.cs](../../../src/Tcode/SettingsHarnessPages.cs)

Checks · [NativeContractTests.cs](../../../tests/Host/Providers/NativeContractTests.cs) · [CodexItemTests.cs](../../../tests/Host/Providers/CodexItemTests.cs) · [HarnessPagesTests.cs](../../../tests/UI/HarnessPagesTests.cs)

### P13

**Live exercise** · Codex handles file and command approvals, questions and MCP elicitation, automatic review, subagents and background terminals.

Approved a one-line file creation, reversed two command approvals, cancelled another command and answered a blocking question with the CLI feature enabled. A separate asynchronous question steered once. Interrupted one of two background processes by ID, then stopped the rest. In five further runs each emitted one interrupted completion and no early success. A controlled automatic reviewer response failed validation and the command stayed blocked. Used the mounted questionnaire to correct two invalid submissions with the same request ID.

**Limits** · The form retry uses a local app-server fixture. Subagent lifecycle uses recorded events. An authenticated review service was unavailable.

Implementation · [CodexRequests.cs](../../../src/Host/Providers/CodexRequests.cs) · [CodexItems.cs](../../../src/Host/Providers/CodexItems.cs) · [CodexSession.cs](../../../src/Host/Providers/CodexSession.cs) · [ProviderForm.cs](../../../src/Host/Providers/ProviderForm.cs) · [ConversationRequests.cs](../../../src/Tcode/ConversationRequests.cs)

Checks · [CodexItemTests.cs](../../../tests/Host/Providers/CodexItemTests.cs) · [ProviderFormTests.cs](../../../tests/Host/Providers/ProviderFormTests.cs) · [QuestionnaireTests.cs](../../../tests/UI/QuestionnaireTests.cs) · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs) · [AgentLifecycleTests.cs](../../../tests/Host/Sessions/AgentLifecycleTests.cs)

### P14

**Live exercise** · pi RPC launch honors project-extension trust, thinking level and resume. Steering, compaction and checkpoint branching preserve the previous conversation branch.

pi 1.10.0 on Node 24.22.3 hid the project command without trust and exposed it with trust enabled. Confirmed a steer in the next request, successful compaction of a longer exchange and rejection of a too-small session. Branched at a checkpoint, undid the branch and kept explicit high effort. Disposed immediately after completion, resumed and forked. All four turns now supplied checkpoints.

Implementation · [PiSession.cs](../../../src/Host/Providers/PiSession.cs) · [PiEvents.cs](../../../src/Host/Providers/PiEvents.cs) · [SessionRewind.cs](../../../src/Host/Sessions/SessionRewind.cs)

Checks · [PiContractTests.cs](../../../tests/Host/Providers/PiContractTests.cs) · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs)

### P15

**Live exercise** · pi relays confirm, select, input and editor requests, extension dialogs and images and commands.

Ran a disposable project extension through pi RPC. The saved receipt contained true, West, Ada, a two-line editor value and a cancelled final input. Compared both PNGs in the real model requests with the originals by byte count and digest.

Implementation · [PiSession.cs](../../../src/Host/Providers/PiSession.cs) · [PiTools.cs](../../../src/Host/Providers/PiTools.cs) · [PiEvents.cs](../../../src/Host/Providers/PiEvents.cs) · [ProviderImages.cs](../../../src/Host/Providers/ProviderImages.cs)

Checks · [PiContractTests.cs](../../../tests/Host/Providers/PiContractTests.cs) · [ProviderFormTests.cs](../../../tests/Host/Providers/ProviderFormTests.cs)

### P16

**Live exercise** · OpenCode uses its native serve --stdio process and local HTTP stream to open, resume and fork. Plugin discovery and live refresh expose commands, models, agents and MCP.

Started OpenCode 2.5.1 via serve --stdio. Observed an initially empty catalog populate. Registered a local agenda command and invoked it with an argument. The expanded text reached the model endpoint. Opened and resumed a three-message thread and forked it under a different session ID. Identified the separate title request and the synthetic fork notice in the HTTP record.

**Limits** · MCP entry merging and malformed configuration handling used controlled cases.

Implementation · [OpenCodeServer.cs](../../../src/Host/Providers/OpenCodeServer.cs) · [OpenCodeSession.cs](../../../src/Host/Providers/OpenCodeSession.cs) · [OpenCodeEvents.cs](../../../src/Host/Providers/OpenCodeEvents.cs)

Checks · [OpenCodeTests.cs](../../../tests/Host/Providers/OpenCodeTests.cs) · [CatalogRefreshTests.cs](../../../tests/Host/Providers/CatalogRefreshTests.cs)

### P17

**Live exercise** · OpenCode steers, interrupts, compacts and moves, attaches skills, accepts permission and form replies and tracks shell and child tasks.

Changed plan to build, set effort and switched automatic permission back to normal. Submitted West through a form and inspected the next request. Denied a shell edit and saw one interrupted turn with no disk change. Stopped a named background command, received a linked explore child result, steered and interrupted separate busy requests, then moved directories. Ran a valid compaction and one rejected summary. The rejection now restores usage and a following prompt completed.

**Limits** · The model data is local. The shell process was stopped by ID. The explore agent completed normally.

Implementation · [OpenCodeSession.cs](../../../src/Host/Providers/OpenCodeSession.cs) · [OpenCodeForms.cs](../../../src/Host/Providers/OpenCodeForms.cs) · [OpenCodeTools.cs](../../../src/Host/Providers/OpenCodeTools.cs) · [OpenCodeEvents.cs](../../../src/Host/Providers/OpenCodeEvents.cs)

Checks · [OpenCodeTests.cs](../../../tests/Host/Providers/OpenCodeTests.cs) · [SessionEventTests.cs](../../../tests/Host/Sessions/SessionEventTests.cs)

### P18

**Live exercise** · OpenCode stages and undoes a rewind of conversation alone or with files including command edits. Later history stays hidden until send.

In a fresh Git repository let the shell replace the text of plan.md. Staged a combined rewind and compared the file with the original. Undo restored the edit. Staged again, sent #3 and inspected the HTTP request. Only #1 and #3 remained and the file matched HEAD. A separate conversation rewind kept an unrelated local file. Sending immediately after undo exposed an empty native execution, now excluded from user turn counts.

Implementation · [OpenCodeSession.cs](../../../src/Host/Providers/OpenCodeSession.cs) · [OpenCodeEvents.cs](../../../src/Host/Providers/OpenCodeEvents.cs) · [SessionRewind.cs](../../../src/Host/Sessions/SessionRewind.cs) · [SessionTimeline.cs](../../../src/Host/Sessions/SessionTimeline.cs)

Checks · [OpenCodeTests.cs](../../../tests/Host/Providers/OpenCodeTests.cs) · [TimelineTests.cs](../../../tests/Host/Sessions/TimelineTests.cs) · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs)

### P19

**Live exercise** · Cursor's native ACP session uses cursor-agent, parameterized models and replay suppression. Questions and plan review and todo and child updates retain Cursor semantics.

Started the official Cursor wrapper in a fresh project. Its CLI status and both native model listing and session creation reported a signed-out profile. Matched the two recorded errors from main. Replayed the separate hand-authored examples for parameterized models, incremental todos, declined tools and three child items under the original task. Checked option IDs and unrepresentable free text separately.

**Limits** · Live resume, plan feedback and questions require a signed-in Cursor account. The schema examples do not demonstrate a successful Cursor turn.

Implementation · [CursorSession.cs](../../../src/Host/Providers/CursorSession.cs) · [AcpEvents.cs](../../../src/Host/Providers/AcpEvents.cs) · [AcpOptions.cs](../../../src/Host/Providers/AcpOptions.cs)

Checks · [CursorEventTests.cs](../../../tests/Host/Providers/CursorEventTests.cs) · [AcpTests.cs](../../../tests/Host/Providers/AcpTests.cs)

### P20

**Live exercise** · Grok agent stdio carries account, model, effort, permission mode and fork state. Interjections, plan and question replies and proactive turns retain delivery order.

Ran Grok against the local model. Changed effort, interjected, answered West, then approved, continued or abandoned three plans. With and without a plan file the following request included the feedback exactly once. A background command delivered one unsolicited third turn after two prompts. Approved a real Visualize request, checked the argument on every update and got one chart in the timeline.

Implementation · [GrokSession.cs](../../../src/Host/Providers/GrokSession.cs) · [GrokEvents.cs](../../../src/Host/Providers/GrokEvents.cs) · [AcpEvents.cs](../../../src/Host/Providers/AcpEvents.cs)

Checks · [GrokTests.cs](../../../tests/Host/Providers/GrokTests.cs) · [ProviderFormTests.cs](../../../tests/Host/Providers/ProviderFormTests.cs)

### P21

**Live exercise** · Grok forks and rewinds by prompt and offers file, conversation or combined restoration with conflict preview.

Recorded checkpoints 0 through 3. Forked before the second prompt and saw only prompts 1 and 4 in the new request. Verified the conversation-only rewind after reopen. Let Grok create departure.txt, edited it outside the agent, checked the conflict preview and confirmed a file-only restore. Repeated with both files and conversation, checking the resulting file and prompt history.

**Limits** · The first-prompt rejection uses the adapter contract test.

Implementation · [GrokSession.cs](../../../src/Host/Providers/GrokSession.cs) · [GrokEvents.cs](../../../src/Host/Providers/GrokEvents.cs)

Checks · [GrokTests.cs](../../../tests/Host/Providers/GrokTests.cs)

### P22

**Live exercise** · Antigravity launches agy ACP per session, tracks parent and child work and handles proactive output, plan and steering.

Restarted agy under the same ID both with and without four attached services. Switched to extra thinking, observed an unavailable auto mode warning and retained the prior permission. The real CLI accepted steering and returned West to a question. An approved sleep ran for three seconds. A scripted child returned its greeting after the main response. One child completion remained attached to its task. The Visualize permission and final card had identical tool names and arguments.

**Limits** · The BYOK tool list did not include enter or exit plan mode. Plan transitions and independent proactive usage totals also use controlled events.

Implementation · [AntigravitySession.cs](../../../src/Host/Providers/AntigravitySession.cs) · [AntigravityChildren.cs](../../../src/Host/Providers/AntigravityChildren.cs) · [AntigravityRecord.cs](../../../src/Host/Providers/AntigravityRecord.cs) · [AcpEvents.cs](../../../src/Host/Providers/AcpEvents.cs)

Checks · [AntigravityTests.cs](../../../tests/Host/Providers/AntigravityTests.cs) · [AcpFormTests.cs](../../../tests/Host/Providers/AcpFormTests.cs)

### P23

**Live exercise** · Antigravity normalizes served model names and watches for sustained silence.

A fresh agy profile showed eight models. Changed Gemini 4 Neon to Gemini 3.1 Pro, selected high thinking, changed it back after reopen and checked the session model and option events. Compared child metadata to the transcript on disk. The child used gemini-4-neon-low and displayed gemini-4-neon. Held one local model response indefinitely. The one-minute watchdog ended it at 16:00.68 with the fifteen-minute silence notice. Left a real write approval pending for 16:24, rejected it and verified the file had not changed.

Implementation · [AntigravitySession.cs](../../../src/Host/Providers/AntigravitySession.cs) · [AntigravityRecord.cs](../../../src/Host/Providers/AntigravityRecord.cs) · [AntigravityChildren.cs](../../../src/Host/Providers/AntigravityChildren.cs)

Checks · [AntigravityTests.cs](../../../tests/Host/Providers/AntigravityTests.cs)

### P24

**Live exercise** · Antigravity alone advertises relayed history for synthetic forks and rewinds. The write journal tracks recoverable file contents.

Through the host sent A, B and C to agy. B and C each rewrote schedule.txt. Forked after A and verified only A was relayed to the new conversation. Changed schedule.txt externally, previewed a combined rewind to before B and saw modified_externally without a disk change. Confirmed the restore and checked the original file, the unaffected platform.txt, prefilled B and the next outbound request containing only A from the old history.

Implementation · [AntigravityJournal.cs](../../../src/Host/Providers/AntigravityJournal.cs) · [SessionForks.cs](../../../src/Host/Sessions/SessionForks.cs) · [SessionRewind.cs](../../../src/Host/Sessions/SessionRewind.cs) · [SessionRelay.cs](../../../src/Host/Sessions/SessionRelay.cs)

Checks · [JournalTests.cs](../../../tests/Host/Providers/JournalTests.cs) · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs)

### P25

**Live exercise** · The searchable marketplace filters native duplicates, resolves platform binary or npx and can reuse a cached registry offline.

Fetched 46 entries from the public ACP registry. The provider list filtered eight duplicate native routes. The 38 visible entries included two unsupported Linux recipes, fast-agent and Minion Code. With connectivity disabled and the fresh cache reused, all 38 entries and flags matched. Compared Gemini's npx recipe with the Amp executable.

**Limits** · Row actions and quoting were mounted separately. The search field was not typed through an OS keyboard in this run.

Implementation · [AcpMarketplace.cs](../../../src/Host/Providers/AcpMarketplace.cs) · [AcpRegistry.cs](../../../src/Host/Providers/AcpRegistry.cs) · [SettingsAcpMarketplace.cs](../../../src/Tcode/SettingsAcpMarketplace.cs)

Checks · [MarketplaceTests.cs](../../../tests/Host/Providers/MarketplaceTests.cs) · [AcpMarketplaceTests.cs](../../../tests/UI/AcpMarketplaceTests.cs)

### P26

**Live exercise** · Registry installation and cancellation preserve agent overrides during updates. Downloaded binaries resolve within their versioned installation.

Upgraded seeded 0.1.0 entries through the host. Cancelled Amp's first installation, verified the prior metadata, then downloaded and checked Amp ACP 0.13.0 using the registry digest. Its versioned executable was 109,713,584 bytes. Gemini resolved to @google/gemini-cli@0.73.0. Both retained their disabled state, environment and quoted arguments. Removal left no managed binaries.

**Limits** · Neither downloaded agent was run during the update test.

Implementation · [AcpMarketplace.cs](../../../src/Host/Providers/AcpMarketplace.cs) · [AcpRegistry.cs](../../../src/Host/Providers/AcpRegistry.cs) · [HarnessProfiles.cs](../../../src/Host/Providers/HarnessProfiles.cs)

Checks · [MarketplaceTests.cs](../../../tests/Host/Providers/MarketplaceTests.cs) · [ProfileTests.cs](../../../tests/Host/Providers/ProfileTests.cs)

### P27

**Live exercise** · Custom ACP agents have editable launch and enablement settings. Removal clears associated models, favorites and managed downloads.

Registered a custom OpenCode ACP command, edited its environment and quoted log-level argument, disabled the agent and confirmed launch was rejected. Re-enabled it, starred a model, sent messages and resumed. Removal erased its favorite and private catalog. The user-managed binary remained.

Implementation · [HarnessProfiles.cs](../../../src/Host/Providers/HarnessProfiles.cs) · [CatalogStore.cs](../../../src/Host/Providers/CatalogStore.cs) · [SettingsAcpMarketplace.cs](../../../src/Tcode/SettingsAcpMarketplace.cs) · [SettingsHarnessAcp.cs](../../../src/Tcode/SettingsHarnessAcp.cs)

Checks · [ProfileTests.cs](../../../tests/Host/Providers/ProfileTests.cs) · [ModelPickerTests.cs](../../../tests/UI/ModelPickerTests.cs)

### P28

**Live exercise** · Pre-turn catalog probes and draft defaults provide models and modes before sending. Live catalogs can arrive during a session.

Probed empty profiles with Codex ACP and pi ACP. Checked sign-in guidance, then refreshed Antigravity before and after switching to a local Gemini endpoint. Probed two OpenCode ACP configurations. Separate drafts started on local/east and local/west with the catalog mode. Checked explicit selections, live model events and a saved draft against the default.

**Limits** · No external browser sign-in was performed. Catalog default changes also use seeded data.

Implementation · [CatalogRefresh.cs](../../../src/Host/Providers/CatalogRefresh.cs) · [CatalogStore.cs](../../../src/Host/Providers/CatalogStore.cs) · [SessionSelection.cs](../../../src/Host/Sessions/SessionSelection.cs) · [ConversationCatalog.cs](../../../src/Tcode/ConversationCatalog.cs)

Checks · [CatalogRefreshTests.cs](../../../tests/Host/Providers/CatalogRefreshTests.cs) · [SessionSelectionTests.cs](../../../tests/Host/Sessions/SessionSelectionTests.cs) · [ModelPickerTests.cs](../../../tests/UI/ModelPickerTests.cs)

### P29

**Live exercise** · Agent switching restores the prior model and options when returning from a pending relay. Command caches distinguish agent and profile.

Ran two OpenCode ACP entries with different local models and slash commands. Selected plan in West, switched to East, set build, then returned before sending. West kept plan, local/west and its commands. Stopped and reopened the process. The session ID and plan persisted. Only a confirmed relay sent West's three messages to East. The separate East thread never appeared. Simulated late updates while switched and checked the receiving process's mode log.

Implementation · [SessionSelection.cs](../../../src/Host/Sessions/SessionSelection.cs) · [SessionEvents.cs](../../../src/Host/Sessions/SessionEvents.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs) · [CatalogStore.cs](../../../src/Host/Providers/CatalogStore.cs)

Checks · [SessionSelectionTests.cs](../../../tests/Host/Sessions/SessionSelectionTests.cs) · [SessionIntegrationTests.cs](../../../tests/Host/Sessions/SessionIntegrationTests.cs)

### P30

**Live exercise** · Generic ACP negotiates authentication, resume and load and wire-defined live options.

Probed Codex ACP and pi ACP without a session. Both reported their advertised authentication choices. OpenCode ACP provided 13 models and nine commands. Changed between build and plan and restored a real conversation. A separate local ACP process advertised load, replayed a message and asked for a permission during load. No duplicate message appeared and the replay request received a cancellation.

**Limits** · No hosted authentication flow was completed.

Implementation · [AcpSession.cs](../../../src/Host/Providers/AcpSession.cs) · [AcpOptions.cs](../../../src/Host/Providers/AcpOptions.cs) · [AcpEvents.cs](../../../src/Host/Providers/AcpEvents.cs) · [ProviderModule.cs](../../../src/Host/Providers/ProviderModule.cs)

Checks · [AcpTests.cs](../../../tests/Host/Providers/AcpTests.cs) · [CatalogRefreshTests.cs](../../../tests/Host/Providers/CatalogRefreshTests.cs) · [AcpFormTests.cs](../../../tests/Host/Providers/AcpFormTests.cs)

### P31

**Live exercise** · HTTP MCP negotiation reports unavailable tools and attaches per-prompt instructions only when appropriate. Attachments follow the negotiated prompt format.

Sent a PNG through OpenCode ACP, inspected its model request and compared the text marker with and without MCP. Four tools were advertised. A second ACP process declined HTTP tools and image input. Both warnings arrived and the transmitted prompt contained only the original text.

Implementation · [AcpSession.cs](../../../src/Host/Providers/AcpSession.cs) · [ProviderContent.cs](../../../src/Host/Providers/ProviderContent.cs) · [McpServer.cs](../../../src/Host/Tools/Mcp/McpServer.cs)

Checks · [AcpTests.cs](../../../tests/Host/Providers/AcpTests.cs) · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs)

### P32

**Live exercise** · Permission replies preserve request and option IDs, labels, tool details and withdrawal. Four choices can include persistent decisions.

OpenCode ACP offered three choices. Allowed one edit, refused another and withdrew a queued approval by ID. A local protocol peer offered four labelled options. A persistent rejection returned the original option ID. Cancelling the next request yielded two resolved events in total and no extra wire reply. A replay during load was cancelled without a new dialog.

**Limits** · The four-option test used a purpose-built peer.

Implementation · [AcpEvents.cs](../../../src/Host/Providers/AcpEvents.cs) · [AcpSession.cs](../../../src/Host/Providers/AcpSession.cs) · [ProviderForm.cs](../../../src/Host/Providers/ProviderForm.cs)

Checks · [AcpTests.cs](../../../tests/Host/Providers/AcpTests.cs) · [AcpFormTests.cs](../../../tests/Host/Providers/AcpFormTests.cs)

### P33

**Live exercise** · ACP clients supply file read and write and terminal creation, output, wait, stop and release where advertised.

A separate ACP process negotiated client services and asked Tcode to write three lines and read only the middle one. A real terminal returned exit 14 with a bounded UTF-8 tail ending in 終点. A second terminal ran until killed and returned 137. Both handles rejected further reads after release.

**Limits** · The peer was a local C# protocol driver.

Implementation · [AcpClient.cs](../../../src/Host/Providers/AcpClient.cs) · [AcpEvents.cs](../../../src/Host/Providers/AcpEvents.cs) · [HarnessProcess.cs](../../../src/Host/Providers/HarnessProcess.cs)

Checks · [AcpTests.cs](../../../tests/Host/Providers/AcpTests.cs)

### P34

**Live exercise** · Harness cards and status banners expose readiness, minimum versions, installation, diagnosis and sign-in guidance. Recheck refreshes status.

Selected a missing Claude binary, then Claude Code 2.1.269 and finally 2.1.346 in the same running app host using refresh_provider_status. The status moved from MissingCli to a 2.1.318 minimum warning and then a signed-out account with no minimum warning. Queried the sign-in, install and diagnosis descriptors.

Implementation · [ProfileChecks.cs](../../../src/Host/Providers/ProfileChecks.cs) · [AccountStatus.cs](../../../src/Host/Providers/AccountStatus.cs) · [Harness.cs](../../../src/Host/Providers/Harness.cs) · [SettingsProviders.cs](../../../src/Tcode/SettingsProviders.cs) · [SettingsHarnessPages.cs](../../../src/Tcode/SettingsHarnessPages.cs)

Checks · [ProfileCheckTests.cs](../../../tests/Host/Providers/ProfileCheckTests.cs) · [HarnessPagesTests.cs](../../../tests/UI/HarnessPagesTests.cs)

### P35

**Live exercise** · Profile settings cover harness-wide and account enablement, display name and accent and autosave on leaving a field.

Renamed Lake District to Coast line with Tab, chose green and read the persisted profile. In a separate app host disabled one Tour account, then the whole harness and re-enabled all. Reopened the SQLite profile and verified the trimmed name and accent.

Implementation · [HarnessProfiles.cs](../../../src/Host/Providers/HarnessProfiles.cs) · [SettingsHarnessAccounts.cs](../../../src/Tcode/SettingsHarnessAccounts.cs) · [SettingsHarnessPages.cs](../../../src/Tcode/SettingsHarnessPages.cs) · [SettingsProviders.cs](../../../src/Tcode/SettingsProviders.cs) · [ConversationCatalog.cs](../../../src/Tcode/ConversationCatalog.cs)

Checks · [HarnessPagesTests.cs](../../../tests/UI/HarnessPagesTests.cs) · [ModelPickerTests.cs](../../../tests/UI/ModelPickerTests.cs)

### P36

**Live exercise** · Run settings expose binary, home, arguments, trust toggles and default permission according to harness support.

Set binary and home paths containing spaces, a quoted system prompt and plan permission. Two real Claude Code turns received the Station 588 prompt and the inherited Ealing Harbour instructions. The first native permission event selected plan. Read back the pi trust switch and checked the Codex arguments and OpenCode home controls were unavailable.

Implementation · [Harness.cs](../../../src/Host/Providers/Harness.cs) · [HarnessProfiles.cs](../../../src/Host/Providers/HarnessProfiles.cs) · [ProviderCapabilities.cs](../../../src/Host/Providers/ProviderCapabilities.cs) · [SettingsHarnessPages.cs](../../../src/Tcode/SettingsHarnessPages.cs) · [SettingsHarnessPermission.cs](../../../src/Tcode/SettingsHarnessPermission.cs)

Checks · [HarnessPagesTests.cs](../../../tests/UI/HarnessPagesTests.cs) · [ProfileTests.cs](../../../tests/Host/Providers/ProfileTests.cs)

### P37

**Live exercise** · Secret writes and environment assembly handle shared, profile and ACP values with unreadable-store feedback.

Set shared and account secrets on a disposable host, replaced the latter and immediately sent a real Claude Code request to a local endpoint. It used the replacement. Two full clients received names without values, a viewer received neither. Cleared both and corrupted the isolated store. A fresh host displayed the fault, refused a write and preserved the damaged bytes. Also covered ACP overrides with fixture profiles. Added and removed TRAIN_TOKEN on the mounted account page, retained the separate API key and checked that neither secret was copied into profile settings.

Implementation · [HarnessProfiles.cs](../../../src/Host/Providers/HarnessProfiles.cs) · [Harness.cs](../../../src/Host/Providers/Harness.cs) · [HostServices.cs](../../../src/Host/HostServices.cs) · [SettingsProviders.cs](../../../src/Tcode/SettingsProviders.cs) · [SettingsHarnessAccounts.cs](../../../src/Tcode/SettingsHarnessAccounts.cs)

Checks · [ProfileTests.cs](../../../tests/Host/Providers/ProfileTests.cs) · [HarnessPagesTests.cs](../../../tests/UI/HarnessPagesTests.cs)

### P38

**Live exercise** · Native MCP discovery reads supported JSON, Codex TOML and OpenCode resolved settings. Integration rows surface native servers, plugin access and native computer use.

Read a local command with private arguments and environment, plus an HTTPS server with a path, query and headers. The list showed dotnet and https://models.example only. Exercised Codex TOML with temporary profiles and OpenCode resolved config with the installed CLI.

Implementation · [NativeMcp.cs](../../../src/Host/Providers/NativeMcp.cs) · [ProviderModule.cs](../../../src/Host/Providers/ProviderModule.cs) · [SettingsHarness.cs](../../../src/Tcode/SettingsHarness.cs) · [SettingsHarnessPages.cs](../../../src/Tcode/SettingsHarnessPages.cs)

Checks · [ProfileTests.cs](../../../tests/Host/Providers/ProfileTests.cs) · [HarnessPagesTests.cs](../../../tests/UI/HarnessPagesTests.cs)

### P39

**Live exercise** · Additional accounts get separate homes, optional configuration inheritance and login. Deletion clears associated favorites, secrets and only a managed home.

Created two Tour accounts with separate homes, one inheriting CLAUDE.md and settings. Its instructions reached the model and the source key did not. Removed both plus two endpoint profiles, checked managed directories, stars and credentials were gone, and verified the external home and protected built-in survived. Tested a legacy account pointing to an external directory separately.

Implementation · [AccountFiles.cs](../../../src/Host/Providers/AccountFiles.cs) · [HarnessProfiles.cs](../../../src/Host/Providers/HarnessProfiles.cs) · [SettingsHarnessModels.cs](../../../src/Tcode/SettingsHarnessModels.cs) · [SettingsHarnessAccounts.cs](../../../src/Tcode/SettingsHarnessAccounts.cs)

Checks · [ProfileTests.cs](../../../tests/Host/Providers/ProfileTests.cs) · [HarnessPagesTests.cs](../../../tests/UI/HarnessPagesTests.cs)

### P40

**Live exercise** · Endpoint capabilities distinguish Claude, Codex and Antigravity environment settings. Claude third-party profiles support custom URLs, models, keys and the Kimi preset.

Used the published Kimi preset with k3[1m] and an isolated custom endpoint. Real Claude Code requests reached the local service with distinct keys for the two selected profiles. Changed local-old to local-new, an existing model, then empty on the mounted form. Checked no duplicate or stale picker entry, cancelled key removal, confirmed it, and added a new key.

**Limits** · Kimi configuration only. Did not send prompts to the paid endpoint.

Implementation · [Harness.cs](../../../src/Host/Providers/Harness.cs) · [HarnessProfiles.cs](../../../src/Host/Providers/HarnessProfiles.cs) · [SettingsHarnessAccounts.cs](../../../src/Tcode/SettingsHarnessAccounts.cs) · [SettingsHarnessModels.cs](../../../src/Tcode/SettingsHarnessModels.cs)

Checks · [ProfileTests.cs](../../../tests/Host/Providers/ProfileTests.cs) · [HarnessPagesTests.cs](../../../tests/UI/HarnessPagesTests.cs)

### P41

**Controlled case** · Auth probes and account summaries supply identity and plan. Affected macOS Claude configurations show shared-credential warnings.

Two released Claude binaries returned signed-out status. An unavailable path failed its probe. A separate child reporting the Claude 2.1.143 protocol returned a Team identity only for East. Both clients saw West signed out and a viewer received no account usage. A controlled Codex server returned its own Plus account summary.

**Limits** · The signed-in plan and legacy macOS behavior use controlled output without paid accounts.

Implementation · [ProfileChecks.cs](../../../src/Host/Providers/ProfileChecks.cs) · [AccountStatus.cs](../../../src/Host/Providers/AccountStatus.cs) · [SettingsHarnessAccounts.cs](../../../src/Tcode/SettingsHarnessAccounts.cs) · [SettingsProviders.cs](../../../src/Tcode/SettingsProviders.cs)

Checks · [ProfileCheckTests.cs](../../../tests/Host/Providers/ProfileCheckTests.cs) · [HarnessPagesTests.cs](../../../tests/UI/HarnessPagesTests.cs)

### P42

**Controlled case** · Login dialogs show URL, code and device flows for Claude, Codex and Antigravity. Submit, cancel and sign-out affect the chosen account.

Drove cancellation and fresh sign-in through child processes speaking the Claude and Antigravity manual-code flows and the Codex device flow. A cancelled code was refused. Confirmed post-login models, read status from a second client and signed out both manual-code providers and the device account. Mounted the account and sign-in forms separately.

**Limits** · No third-party OAuth authorization or changes to a personal account.

Implementation · [ProfileLogin.cs](../../../src/Host/Providers/ProfileLogin.cs) · [LoginOutput.cs](../../../src/Host/Providers/LoginOutput.cs) · [SettingsHarnessLogin.cs](../../../src/Tcode/SettingsHarnessLogin.cs) · [SettingsHarnessAccounts.cs](../../../src/Tcode/SettingsHarnessAccounts.cs)

Checks · [ProfileCheckTests.cs](../../../tests/Host/Providers/ProfileCheckTests.cs) · [HarnessPagesTests.cs](../../../tests/UI/HarnessPagesTests.cs)

### P43

**Controlled case** · Model refresh uses the built-in account for shared lists. Live model adoption protects that catalog from secondary accounts.

Held a primary Codex model lookup open while an East session supplied another model. Verified live secondary and shared caches, the second full client, a view-only client and the profile picker. The Work selection and favorite survived switching to ACP and back. Restricted control returned the authorized Work label and custom model without another account's private entries.

**Limits** · Used controlled app-server processes with two different catalog replies.

Implementation · [CatalogRefresh.cs](../../../src/Host/Providers/CatalogRefresh.cs) · [CatalogStore.cs](../../../src/Host/Providers/CatalogStore.cs) · [ProviderCatalog.cs](../../../src/Host/Providers/ProviderCatalog.cs) · [ProviderModule.cs](../../../src/Host/Providers/ProviderModule.cs) · [ConversationCatalog.cs](../../../src/Tcode/ConversationCatalog.cs) · [SettingsHarnessModels.cs](../../../src/Tcode/SettingsHarnessModels.cs) · [ControlSettings.cs](../../../src/Host/Tools/Control/ControlSettings.cs)

Checks · [CatalogRefreshTests.cs](../../../tests/Host/Providers/CatalogRefreshTests.cs) · [ProfileTests.cs](../../../tests/Host/Providers/ProfileTests.cs) · [ModelPickerTests.cs](../../../tests/UI/ModelPickerTests.cs) · [ControlEvidenceTests.cs](../../../tests/Host/Tools/ControlEvidenceTests.cs)

### P44

**Live exercise** · Custom, hidden and favorite models affect order and duplicate handling. Favorite commands carry profile or agent context.

Submitted duplicates, padded and blank custom IDs, hid west and starred harbour under two accounts. After reopening the app host, removing one star kept the other. Exercised keyboard selection and per-agent favorite commands on the mounted picker.

Implementation · [HarnessProfiles.cs](../../../src/Host/Providers/HarnessProfiles.cs) · [ConversationCatalog.cs](../../../src/Tcode/ConversationCatalog.cs) · [SettingsHarnessModels.cs](../../../src/Tcode/SettingsHarnessModels.cs)

Checks · [ModelPickerTests.cs](../../../tests/UI/ModelPickerTests.cs) · [HarnessPagesTests.cs](../../../tests/UI/HarnessPagesTests.cs)

### P45

**Controlled case** · Claude and Codex usage and Antigravity quotas expose scoped windows and resets. Refresh can reuse a session and retain prior values on failure.

Read get_usage from an installed signed-out Claude Code process. Sent controlled five-hour and weekly windows through the host for Claude and Codex, plus North and South Antigravity groups. The East Codex session served both usage RPCs on its original process. Disabled the quota replies. Each host response preserved the previous windows, scopes, resets and fetch time with an error. Checked logout cleared the stale Claude sample.

**Limits** · Quota and plan values were supplied by local child processes.

Implementation · [ProfileUsage.cs](../../../src/Host/Providers/ProfileUsage.cs) · [AccountUsage.cs](../../../src/Host/Providers/AccountUsage.cs) · [SettingsProviders.cs](../../../src/Tcode/SettingsProviders.cs)

Checks · [AccountUsageTests.cs](../../../tests/Host/Providers/AccountUsageTests.cs) · [ProfileCheckTests.cs](../../../tests/Host/Providers/ProfileCheckTests.cs)

### P46

**Live exercise** · Provider version checks use upstream release sources and installation details.

Disabled automatic checks and requested versions from the second client. Installed two controlled packages with real npm 11.19.1 into an empty prefix and served a newer version from a disposable loopback registry. Compared the system Git executable as a read-only dpkg and apt probe. It returned 2.47.3 with a manual upgrade command.

**Limits** · The package contents and version feed were controlled. No system package was changed.

Implementation · [ProviderUpdates.cs](../../../src/Host/Providers/ProviderUpdates.cs) · [InstallLanguages.cs](../../../src/Host/Providers/InstallLanguages.cs) · [InstallProbe.cs](../../../src/Host/Providers/InstallProbe.cs) · [InstallSystem.cs](../../../src/Host/Providers/InstallSystem.cs) · [SettingsHarnessPages.cs](../../../src/Tcode/SettingsHarnessPages.cs)

Checks · [ProviderUpdatesTests.cs](../../../tests/Host/Providers/ProviderUpdatesTests.cs) · [RuntimeTextTests.cs](../../../tests/UI/RuntimeTextTests.cs)

### P47

**Live exercise** · Selected CLI updates run sequentially with progress, completion, cancellation and manual commands for updates requiring a terminal.

Queued two real npm installations plus a duplicate. Reproduced a missing command after interrupted installation. With the fix, cancelled while fetching the second archive and retained its old executable. A 403 response remained visible through recheck. Retried successfully. Separately stopped twice during postinstall and submitted another run. The active install finished, with no second download or overlapping installer. Verified both executables at 1.3.5.

**Limits** · Used harmless packages in an isolated prefix. The terminal-only apt command was inspected without executing it.

Implementation · [ProviderUpdates.cs](../../../src/Host/Providers/ProviderUpdates.cs) · [InstallLanguages.cs](../../../src/Host/Providers/InstallLanguages.cs) · [SettingsProviders.cs](../../../src/Tcode/SettingsProviders.cs) · [RuntimeOperations.cs](../../../src/Tcode/RuntimeOperations.cs)

Checks · [ProviderUpdatesTests.cs](../../../tests/Host/Providers/ProviderUpdatesTests.cs) · [RuntimeTextTests.cs](../../../tests/UI/RuntimeTextTests.cs) · [PackageUpdate.cs](../../../tests/Harness/PackageUpdate.cs)

### P48

**Live exercise** · Plugin pages distinguish account, user and project context. Shared project settings show readiness and listing state.

Connected two host clients with separate Claude project folders, switched one to the other project and back, then opened a missing folder. Checked separate North and South views, the missing-folder error and two account rows. Mounted a Fuju dialog while one Grok account was still loading. Its checkbox appeared in place when the listing completed.

**Limits** · The delayed account used a controlled CLI.

Implementation · [PluginManagement.cs](../../../src/Host/Providers/PluginManagement.cs) · [SettingsPlugins.cs](../../../src/Tcode/SettingsPlugins.cs) · [SettingsCompactPlugins.cs](../../../src/Tcode/SettingsCompactPlugins.cs) · [SettingsDesktopPlugins.cs](../../../src/Tcode/SettingsDesktopPlugins.cs)

Checks · [PluginTests.cs](../../../tests/Host/Providers/PluginTests.cs) · [PluginResponsiveLayoutTests.cs](../../../tests/UI/PluginResponsiveLayoutTests.cs)

### P49

**Live exercise** · Listing and operation state support cancellation and shared project relisting and command refresh.

Stopped Claude marketplace discovery and saw the stopped reason. Installing in the shared project refreshed both accounts, including the other account’s stale command cache. Removed the installation and source again. Declined and cancelled an outstanding Grok trust prompt separately.

Implementation · [PluginManagement.cs](../../../src/Host/Providers/PluginManagement.cs) · [ProviderModule.cs](../../../src/Host/Providers/ProviderModule.cs) · [SettingsPlugins.cs](../../../src/Tcode/SettingsPlugins.cs)

Checks · [PluginTests.cs](../../../tests/Host/Providers/PluginTests.cs)

### P50

**Live exercise** · Command preview and confirmation bind consent to the operation and affected marketplace entries.

Inspected each account’s command in a mounted Fuju dialog, selected both, unchecked the first, then cancelled. Grok issued its own trust challenge. Declined once and accepted a later request. With a Claude source removal pending, installed another item in the CLI. Acceptance returned a new request listing the new item. Declined and checked it still existed before explicit cleanup.

**Limits** · The two-account command preview used a controlled Grok process. The catalog changes and trust prompt used real CLIs.

Implementation · [ProviderPluginCommand.cs](../../../src/Common/ProviderPluginCommand.cs) · [SettingsPluginBrowser.cs](../../../src/Tcode/SettingsPluginBrowser.cs) · [SettingsPlugins.cs](../../../src/Tcode/SettingsPlugins.cs) · [PluginManagement.cs](../../../src/Host/Providers/PluginManagement.cs)

Checks · [PluginTests.cs](../../../tests/Host/Providers/PluginTests.cs) · [PluginResponsiveLayoutTests.cs](../../../tests/UI/PluginResponsiveLayoutTests.cs)

### P51

**Live exercise** · Claude installs, removes, toggles and updates plugins in user, project and local scopes and supports adding and removing marketplaces.

Added a local marketplace in Claude Code. Ran enable, disable, enable, update and uninstall for user, project and local installations in turn, reading back versions 1.0 → 1.1 → 1.2 → 1.3. Declined source removal, then confirmed it and read back the empty list.

Implementation · [MarketPlugins.cs](../../../src/Host/Providers/MarketPlugins.cs) · [PluginManagement.cs](../../../src/Host/Providers/PluginManagement.cs) · [ProviderPluginCommand.cs](../../../src/Common/ProviderPluginCommand.cs)

Checks · [PluginTests.cs](../../../tests/Host/Providers/PluginTests.cs)

### P52

**Live exercise** · Codex app-server plugin and marketplace operations install, remove and toggle user plugins. Grok installs, updates and removes user plugins and manages marketplaces.

Codex app-server added the test marketplace and installed its user plugin. Read back disabled, then enabled. Uninstalled and verified source removal after a declined attempt. Installed the Grok plugin after separate trust confirmation, updated 1.0 to 1.1, uninstalled and removed its source.

Implementation · [CodexPlugins.cs](../../../src/Host/Providers/CodexPlugins.cs) · [MarketPlugins.cs](../../../src/Host/Providers/MarketPlugins.cs) · [PluginManagement.cs](../../../src/Host/Providers/PluginManagement.cs)

Checks · [PluginTests.cs](../../../tests/Host/Providers/PluginTests.cs)

### P53

**Live exercise** · pi source packages support user and project install, update and removal. OpenCode package commands operate on the global configuration.

pi installed, updated and removed a local package exposing a skill in both user and project lists. OpenCode’s global Git server package moved from a1975a2 to 1e42062. A TUI-only package in cli.json moved from 47627ce to 5383355. Both lists emptied after removal. Reproduced a service port collision and an empty startup list before switching to a private ready endpoint.

**Limits** · Used disposable local Git sources.

Implementation · [SourcePlugins.cs](../../../src/Host/Providers/SourcePlugins.cs) · [OpenCodeServer.cs](../../../src/Host/Providers/OpenCodeServer.cs) · [PluginListing.cs](../../../src/Host/Providers/PluginListing.cs) · [ProviderPluginCommand.cs](../../../src/Common/ProviderPluginCommand.cs)

Checks · [PluginTests.cs](../../../tests/Host/Providers/PluginTests.cs) · [OpenCodeTests.cs](../../../tests/Host/Providers/OpenCodeTests.cs)

### P54

**Live exercise** · Antigravity installs from the official marketplace, GitHub or local paths and toggles or removes user plugins. Cursor delegates to its editor and generic ACP has no plugin commands.

Antigravity installed a local path, disabled, re-enabled and removed it. Inspected the Cursor editor-only message in the rendered settings and verified the host rejected a direct listing. The generic ACP capability set advertised no actions, scopes or marketplace.

**Limits** · No third-party installs from the public marketplace or GitHub.

Implementation · [SourcePlugins.cs](../../../src/Host/Providers/SourcePlugins.cs) · [ProviderCapabilities.cs](../../../src/Host/Providers/ProviderCapabilities.cs) · [SettingsDesktopPlugins.cs](../../../src/Tcode/SettingsDesktopPlugins.cs) · [SettingsPlugins.cs](../../../src/Tcode/SettingsPlugins.cs)

Checks · [PluginTests.cs](../../../tests/Host/Providers/PluginTests.cs) · [PluginResponsiveLayoutTests.cs](../../../tests/UI/PluginResponsiveLayoutTests.cs)

### P55

**Live exercise** · Side questions ask Claude, Codex, Grok or OpenCode about the current conversation during or after a turn. The answer belongs only to the requesting view.

Sent /btw questions to Codex, Grok, OpenCode and Claude Code through ask_side_question, once at rest, once while the active main response was held and once after a process restart. All 12 returned the scripted answer Platform 21 and carried prior context. Only OpenCode supplied the extra instructions. The final main request and event files contained no side question or answer. Three main turns per thread. On a mounted Fuju composer, two requests completed out of order. Switching away hid both, returning restored them, the clipboard received the second answer and a rejected request produced no normal turn.

Implementation · [SideQuestions.cs](../../../src/Host/Providers/SideQuestions.cs) · [SideQuestions.cs](../../../src/Host/Sessions/SideQuestions.cs) · [ConversationSideQuestions.cs](../../../src/Tcode/ConversationSideQuestions.cs)

Checks · [SideQuestionTests.cs](../../../tests/UI/SideQuestionTests.cs) · [SideQuestionTests.cs](../../../tests/Host/Sessions/SideQuestionTests.cs)

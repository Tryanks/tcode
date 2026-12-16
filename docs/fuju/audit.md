# Tcode on Fuju · Architecture audit

[Review request](https://github.com/Tryanks/tcode/pull/1250#pullrequestreview-6326912375) · [Feature map](feature-map.md)

The migration target is all of the product. The earlier C# experiment remains in history for inspection. The [maintainer principles and process](../../CONTRIBUTING.md) govern the redesign.

| Snapshot | Role |
|---|---|
| [main at 8f53c7db](https://github.com/Tryanks/tcode/tree/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8) | Product baseline, v0.5.8 release cut, protocol 38. Includes the recent fixes for fork ancestry, pending handoff after restart and Antigravity effort changes. |
| [53efba6d](https://github.com/jiayuqi7813/tcode/tree/53efba6d493d7e0938658948cae78448c240b926) | Reviewed C# experiment. Relative to the baseline, 1,237 files disappeared, 52 appeared and four changed. The decisions lost at those boundaries matter more than the counts. |

## What went wrong in the experiment

| Boundary | What the candidate actually does | Contract to protect |
|---|---|---|
| Host | [Startup](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/TcodeApp.cs#L66-L93) gives every window one `Workspace`. [Shell](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/Shell.cs#L30-L53) owns terminal lifetime. A second window sees the same library but cannot attach to an independently owned host. | A host owns providers, projects, thread logs and terminals. A view can leave without terminating work. A single desktop can display several hosts, even when identifiers coincide. |
| Agent | [Routing](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/Agents/CliAgent.cs#L20-L46) sends OpenCode and Cursor through generic ACP and shares the same reader with Grok and Antigravity. [Contracts](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/Agents/Contracts.cs#L10-L23) reduces output to a kind and string, with a yes/no callback. [History](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/Library.cs#L50-L62) joins adjacent roles. | Keep all seven native adapters and their own semantics, including the ones that share ACP machinery. Preserve native IDs, options, structured tool results, images, errors, command feedback, usage and timing. One typed fold must work for live events and persisted history. |
| User intent | [pi](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/Agents/Pi.cs#L66-L76) cancels interactive questions. [ACP](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/Agents/Acp/AcpAgent.cs#L264-L279) offers only one-shot choices. [Its test](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/tests/Acp/AcpTests.cs#L46-L73) even expects cancellation for an always-only request. | Preserve the exact options and request ID. [The baseline contract](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/agent/src/acp_session/tests.rs#L558-L606) demonstrates why a passing replacement test can still lock in lost behavior. A client may leave an outstanding request for another client. |
| Tools and reach | [The ACP launch](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/Agents/Acp/AcpAgent.cs#L143-L161) supplies an empty MCP list. [Preview](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/Preview/PreviewPage.cs#L15-L43) can open a URL on the viewing device. [Reviews](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/Review/GitHubReviews.cs#L46-L104) uses GitHub CLI. | Preserve scoped MCP registration and disclosure, tunnels to the project's actual host, SSH and editor handoff, all forge adapters, phone and tablet clients. |
| Browser | [Launch options](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/TcodeApp.cs#L8-L39) allow a network listen address. [Startup](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/TcodeApp.cs#L88-L105) logs a URL with a bearer token. [The smoke test](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/tests/BrowserTests.cs#L28-L45) fetches HTML and scripts. It never attaches a scoped client. | A URL by itself must confer no control. Authenticate the device, encrypt end to end, bind a principal to each connection and apply the same host policy on every surface. |
| Data | [LibraryStore](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/Library.cs#L82-L135) opens a new file under `TCODE_HOME` or local application data. There is no path from the released store. [ImageArchive](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/ImageArchive.cs#L12-L49) can lose the key of a missing image. | Keep existing profiles readable and resumable. Preserve identifiers and recoverable references even on an incomplete import. Give a user of the experiment an explicit import path too. |
| Governance and validation | [The replacement workflow](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/.github/workflows/verify.yml#L6-L40) builds three desktop packages. Mobile, Web client, container, dependency and release coverage vanished from the effective PR, along with the maintained contribution process. | Keep baseline checks while replacements are proved. Demonstrate product contracts on real clients and agents. A green packaging job proves packaging. |

There are useful ideas to keep from this work. [The streaming answer view](https://github.com/jiayuqi7813/tcode/blob/53efba6d493d7e0938658948cae78448c240b926/src/Chat/Transcript.cs#L105-L119) uses Fuju.Markdown. The application can serve browser assets itself. A real PTY and a real published executable are useful test boundaries. Move these behind the owners below.

## Findings in main

These are source traces. A **risk** describes an interleaving or user outcome that still needs a live check. Each finding names the decision that should move, the proposed owner and a way to disprove the diagnosis. Historical references explain how a split arose. They do not authorize removing a feature.

### A01 · Starting a host depends on the window's clock

[Desktop startup](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/app/src/main.rs#L167-L184) and [server startup](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/headless/src/main.rs#L127-L171) separately compose the store, machine link, services, MCP and multiplexer. The desktop calls [LocalKernel::own](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/app/src/main.rs#L718-L743) on the UI path. [The subscription](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/app/src/main.rs#L375-L412) polls once per millisecond, times out after five seconds and discards unrelated messages on that control link. The shared shell in `8be79614` added the wait. `639e5da6` made failure visible, which should stay.

**Redesign.** `App` starts or attaches to one `Host` per profile. The host reports migration, ready with the first settings snapshot, failure or cancellation asynchronously. `Client` subscribes without blocking its event loop. Keep remote-only navigation and local retry usable. Preserve the distinction between desktop capabilities and a displayless launch.

**Check.** Start a profile needing migration, cancel, restart, then delay readiness while using a paired machine. Show the real startup error if one occurs. Opening another window must leave one writer and one host.

### A02 · Shutdown can lose a storage failure

[The host](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/pipe.rs#L460-L476) reports a failed or closed write barrier. [HostLink](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/client/src/lib.rs#L915-L925) returns it. [Desktop quit](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/app/src/main.rs#L341-L350) discards the result. [Server shutdown](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/headless/src/main.rs#L250-L284) builds a second request by hand and accepts a matching ID regardless of the result. End of stream also leaves the loop. These paths date to `1534fe8f` and `6db2bda1`.

**Redesign.** `Host.Lifetime` owns draining, flushing and the terminal outcome. `App` distinguishes detaching a view from stopping the host. A desktop quit prompt and a noninteractive exit both consume that outcome. A disconnect before acknowledgment is indeterminate. Never label an unconfirmed flush successful.

**Check.** Close a view with a live terminal, then quit the owning host with a disposable profile whose final write fails. Inspect the displayed reason, process exit and recoverability on reopening.

### A03 · Caller context is mutable state on the host loop

[HostCx](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/host.rs#L27-L54) combines the mailbox and clock with caller identity, attribution, scope and delivery key. [Dispatch](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/pipe.rs#L380-L504) resets several fields on denial, duplicate delivery and normal return. [Scheduled delivery](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/send.rs#L109-L128) temporarily swaps fields again. The shared-space work in `16a2e8a8` and `b2f228d7` made attribution essential. The repeated cleanup is a maintenance risk. This does not establish an authorization failure.

**Redesign.** `Host.Admission` derives an immutable request context from the authenticated attachment. The host determines grants and rechecks current policy at use. Carry actor, space, origin and delivery identity together through scheduled work and callbacks. Keep the clock, scheduler and output channel separate. A model action, a user's action and a machine callback retain distinct origins.

**Check.** Interleave a local send, a space member's scheduled send, a denied command and a child reply. Check attribution in both live and replay views and ensure a change of membership takes effect for outstanding work.

### A04 · Acknowledgment can disagree with submission

When an attachment cannot be read, [assembly](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/sessions.rs#L126-L147) correctly reports the error and refuses the turn (`55ec08d0`). [Send](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/send.rs#L6-L20) then returns normally. [Dispatch](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/pipe.rs#L695-L698) uses the unit form for send, schedule, handoff and steer, returning [success](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/pipe.rs#L735-L738). The [history test](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/tests/history.rs#L1421-L1451) checks the missing turn and error but discards the reply. A client can acknowledge a write that never reached the queue.

**Redesign.** `Host.Drafts` resolves the selected attachment IDs, preserving order while reads happen off the command loop. `Host.Turns` answers the delivery key with rejection and the original error, or admission and a queue ID. Only admission consumes draft context. Harness acceptance and completion are later, separate events.

**Check.** Remove a selected file before each of the four actions. Keep the unsent content recoverable in the initiating view. Replace the file, retry and observe exactly one prompt on both clients.

### A05 · A scheduled worktree depends on the viewer

[Scheduling](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/send.rs#L40-L61) intentionally defers new-worktree setup. [The last unsubscribe](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/sessions.rs#L108-L124) parks a thread. [At the deadline](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/send.rs#L98-L193) the watched branch calls the normal preparation logic. The parked branch clears deadlines and can start the session [from existing metadata](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/lifecycle.rs#L29-L89). This interaction between `bbcdd5cb` and `f272801c` risks running the first turn in the wrong checkout. Separately, a [held queue](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/active_session.rs#L290-L295) can share an [idle provider's eviction lifetime](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/lifecycle.rs#L549-L660).

**Redesign.** `Host.Turns` owns a queue for the thread, independent of viewers and child-process residency. A due message, retry or release goes through the same workspace, handoff, identity and launch decisions. `Host.Worktrees` reports prepared or failed with the actual root. Keep a failed item and its original seed available.

**Check.** Send `/later` in a fresh worktree and compare staying, switching away and reconnecting. Confirm the actual working directory. Rewind, let the provider go idle and check the held messages on the next send.

### A06 · Live state and replay have two mutable readers

[History](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/history.rs#L452-L507) maintains an indexed timeline. [Event handling](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/events.rs#L610-L733) also updates a resident timeline. [Handoff](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/send.rs#L462-L467) and [snapshots](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/snapshots.rs#L1417-L1474) can read different representations. The cache in `62a1e798` supports paging. No divergent transcript was observed.

**Redesign.** `Host.History` owns ordered records, checkpoints and their cursors. `Core.Timeline` is the deterministic fold used by every reader. Rehydrate an indexed snapshot plus the ordered tail. Keep live process state separate. A stale load cannot replace a newer projection.

**Check.** Compare IDs, tools, text, superseded turns and attachments after live streaming, paging backward, rewind, reconnect and cold reopen. Replaying an event must never launch a tool.

### A07 · A plugin listing can change its project underneath a client

[CatalogKey](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/plugins.rs#L13-L25) distinguishes user and project with a Boolean. [Changing roots](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/plugins.rs#L191-L224) reuses the latter slot. [The settings page](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/plugins_settings.rs#L337-L365) remembers each root requested. In A → B → A, A's listing may be gone while the page suppresses the request. [An absent catalog](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/plugins_settings/project.rs#L309-L327) looks like an ongoing load. `4f5c5654` supported invalidating shared project state across accounts.

**Redesign.** `Host.Plugins` keys a catalog by profile, exact project root or user scope, and launch generation. It owns loading, staleness, challenge, operation and result. Invalidate affected accounts together. Clients subscribe to the selected key and can retrieve a missing snapshot.

**Check.** Use two Claude accounts, two roots with different plugins and two clients. Change roots without closing settings, cancel a refresh and confirm a shared change in the intended project only.

### A08 · Discovery loses the difference between failure and absence

[The ACP probe](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/acp.rs#L302-L355) logs failure. A later session's list is ignored when the first catalog is absent. [Provider status](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/protocol/src/event.rs#L83-L99) cannot present that per-agent failure. [Native discovery](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/providers.rs#L434-L455) and [session adoption](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/providers.rs#L1781-L1805) protect the built-in catalog, but accounts of one kind may have different entitlements. The latter is a risk to verify with real accounts (`051fb80d`, `0f7cd2eb`).

**Redesign.** `Host.Harnesses` owns observations by profile or installed ACP ID, endpoint and configuration revision. Keep unknown, loading, empty, ready, stale and failed distinct. Accept an authoritative session listing after a failed probe. Keep the source default distinct from the current selection. Share only observations from equivalent environments. Redact credentials.

**Check.** Fail an initial probe, sign in, obtain the first live catalog, then switch to an account with different models while a refresh is in flight. Check a second client and a reopened draft.

### A09 · Interruption can wait behind the operation it should interrupt

[The actor](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/agent/src/actor.rs#L73-L115) awaits the current handler. [OpenCode](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/agent/src/opencode.rs#L582-L622) performs [synchronous HTTP work](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/agent/src/opencode.rs#L3013-L3058) on this path (`4080a665`). An interrupt or stream update can wait behind an outstanding request. [Force termination](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/send.rs#L942-L1011) already has a separate process path. No live hang is claimed.

**Redesign.** `Providers.OpenCode` owns the native server, asynchronous requests, event stream and correlated completions. Keep one ordered session reducer and a way to deliver interruption independently. `Host.Sessions` distinguishes stopping during launch, native interruption, terminal turn result and explicit force termination. Preserve operational bounds until the user has a working cancel path.

**Check.** Interrupt during launch and during a busy real session. Observe the final status, the next queued turn and resume. Test explicit termination separately.

### A10 · Child reports double as control messages

[Orchestration](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/orchestrate.rs#L722-L842) formats notices. [Core](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/core/src/notice.rs#L184-L264) recovers structure from prose. A quoted notice inside a report can resemble another card. [The report reader](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/core/src/session.rs#L792-L807) accepts a call that is no longer in progress. [Settlement](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/orchestrate.rs#L612-L674) can consider a report before a failure. An unsuccessful call retaining its input is a case to verify (`efaea327`, `30cf7ebd`).

**Redesign.** `Host.Collaboration` records the lead, child, owning machine, expected reply, request, options, outcome and exact model-facing text separately. `UI.Agents` renders typed notices. Count a result against the open expectation only with success evidence. Preserve replacement reports, explicit fallback, native subagents and user-visible injections.

**Check.** Quote a notice in a report, deny one request, finish another, and reconnect the lead. Verify one resolution per pending request, across two machines as well as locally.

### A11 · The waiter, connection and browser disagree about delivery

[PR actions](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/protocol/src/command.rs#L224-L246) are one-shot. [The client](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/client/src/lib.rs#L842-L901) fails unretained waiters on disconnect. [Transport cleanup](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/client/src/outgoing.rs#L184-L202) drops keyed lines, while [native](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/traverse/src/client.rs#L1129-L1154) and [Web](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/web/src/transport.rs#L432-L442) can retain unsent non-subscriptions across reconnect. The [existing test](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/client/src/lib.rs#L1422-L1444) already drained the request. A buffered action may outlive its waiter. Separately, [browser storage](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/web/src/host.rs#L304-L326) replaces a whole outbox per host. Two offline tabs can overwrite each other's pending work.

**Redesign.** `Client.Delivery` owns connection-bound requests, replaceable subscriptions and durable keyed writes. Discard unsent one-shots with the old connection. Report uncertainty after an attempted write whose outcome is unknown. Reconcile before retry. Store pending entries per profile, host, device and key with independent retirement. Restore scope, then subscriptions, then eligible writes. Keep secret operations out of persistent queues.

**Check.** Disconnect before send and before acknowledgment. Queue two distinct offline messages in two tabs, reload, reconnect and verify both arrive once. A forge action or terminal input must never run on reconnect by accident.

### A12 · Reachability, directory membership and effective access are different

[Group selection](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/shell/hosts.rs#L170-L215) reads device state during rendering. [Saved host changes](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/shell/hosts.rs#L288-L347) can interpret a failed group read as departure. [Some machine operations](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/machines/remote.rs#L338-L386) return an applied result with a queued explanation while the peer is unreachable. Offline delivery is intentional. Losing the distinction is avoidable.

**Redesign.** `Client.Machines` publishes the last readable directory separately from live transport status. `Host.Hosting` owns desired and applied listener configuration and authorization. `Host.Groups` keeps durable, typed pending intents, last known state and remote references. Only a destination acknowledgment confirms completion. No remote transcript is copied into a lead host's store.

**Check.** Make a throwaway directory unreadable, then restore it. Cancel a remote child offline, reconnect, and repeat while group membership changes. Check interrupted project moves on both peers before assigning ownership.

### A13 · The activity list limits a model-facing guarantee

[Control's tool descriptions](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/control-mcp/src/lib.rs#L32-L33) promise deduplication while the host runs. [Remembered replies](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/control/mod.rs#L352-L363) use the same 200-item limit as [visible activity](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/control/mod.rs#L511-L518) (`6eaa48df`). Enough unrelated calls can evict the reply for a keyed send or fork. Starting a thread already has a separate provenance check.

**Redesign.** `Host.Control` owns operation identity and acknowledgments independently of the activity view. Scope by machine, caller, tool and request. Keep the advertised lifetime. Feed accepted, refused and completed outcomes through the same owners as UI actions. Preserve the difference between targeting a thread in Control and working on the current thread in Pull Request MCP.

**Check.** Retry a keyed send after the visible activity rolls over. Check the receiving thread, the caller's result and the audit trail. Repeating the ID for a different caller must remain independent.

### A14 · Terminal input and tab targeting lack a reliable outcome

[PTY enqueue](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/term/src/pty.rs#L224-L232) can fail. [The terminal](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/term/src/lib.rs#L283-L285) drops that result and [Control](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/control/operate.rs#L1371-L1392) reports “written”. A closed PTY may retain a readable grid. [Restart and split](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/terminal_drawer.rs#L694-L713) first activate a tab, then use [commands without a tab ID](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/protocol/src/command.rs#L81-L83). Another client can switch the target in between.

**Redesign.** `Host.Terminals` owns a PTY, grid, generation and write result per terminal. Separate queued input from completion and report the actual failure. Keep readable final output. Send the intended terminal ID with targeted actions where the negotiated protocol permits, serializing older operations at their owner.

**Check.** Type into a real shell before and after exit. Interleave split and restart from two devices. Verify the intended pane, replayed frame, scrollback and exit status.

### A15 · Preview and Visualize report different kinds of success

[Preview requests](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/preview.rs#L73-L103) remember the rendering client. [A late reply](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/preview.rs#L196-L264) can consult a newer renderer or clear its input indicator after takeover. [Visualize](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/visualize-mcp/src/lib.rs#L117-L175) answers `rendered` after validating a source that [a client](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/chat/components/visualize.rs#L97-L149) may later fail to read.

**Redesign.** `Host.Preview` binds a request to a renderer epoch and input revision. Retire that epoch's calls on handoff. `Host.Visualize` reports acceptance of a visual source and retains the legacy field's meaning. The local viewer owns loading, display and failure. Keep static visuals isolated from interactive preview.

**Check.** Move an active preview to a second device during a snapshot. Check current input status and that the action ran once. Reopen a path-backed visual after moving its file.

### A16 · Empty selection and retry can perform unintended Git work

[The picker](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/core/src/git.rs#L249-L259) represents no selected files as an empty vector. [The dialog](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/commit_dialog.rs#L77-L123) can still generate a message or confirm. [Diff context](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/services/src/git.rs#L508-L536) and [staging](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/services/src/git.rs#L601-L610) both treat empty like all. [Commit and push](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/services/src/git.rs#L571-L586) can commit successfully before a failed push. [Retry](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/git.rs#L87-L146) captures the original compound operation. The selection test in `9504562d` stops before Git.

**Redesign.** `Host.Git` owns the checkout, explicit all, nonempty selection or none, and the completed step. Share that selection with prompt generation. On none, preserve the index and skip model invocation. On partial failure keep the commit ID, original Git error and a push-only retry for the unchanged target.

**Check.** In a disposable checkout, uncheck everything, then select one file alongside unrelated staged changes. Use a local rejecting remote. Edit after the failed push and ensure retry leaves exactly one intended commit.

### A17 · The patch is an incomplete file manifest

[The local parser](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/services/src/git.rs#L96-L151) requires rename or old/new path markers. `git diff b76e9ded^ b76e9ded -- docs/images/chat-light.png` produced only a header, an index line and a binary line here. That section has no path this parser accepts. [Agent patches](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/agent/src/lib.rs#L2379-L2448) and [forge patches](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/services/src/forge.rs#L298-L322) already preserve different evidence.

**Redesign.** `Core.Diff` keeps file identity, operation, modes, optional patch and availability separate. `Host.Git` obtains paths from Git's machine-readable records. Preserve binary, rename, mode-only, truncated and unparseable results, with full content retrieval where possible.

**Check.** Compare the file list with Git for the example, a nested checkout, a rename, executable-bit change, untracked file and partial patch.

### A18 · Reviewed files can follow the wrong page

[The delayed batch](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/pull_requests/files.rs#L300-L359) looks up the current page when it flushes. [The same view](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/pull_requests/detail.rs#L264-L286) can change stack layers. [Local forge marks](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/services/src/forge/viewed.rs#L42-L101) can substitute an empty map on read failure and overwrite earlier marks on save.

**Redesign.** `Host.Reviews` owns marks by account, repository, PR, path and displayed revision. Accept intent immediately and batch by that identity. Report stale, refused or applied. Preserve unreadable bytes until recovery. Keep GitHub's native marks and the other forges' local marks distinct.

**Check.** Mark A, switch to B, reopen from another client, then repeat with a changed head and a damaged local store.

### A19 · Imported history can overstate what survived

[Image decoding](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/services/src/store/codec.rs#L344-L378) can return partial content with a missing flag. [Store reads](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/services/src/store/mod.rs#L871-L876) log it. [Transfer](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/services/src/store/moves.rs#L49-L65) can therefore hash a reconstruction already missing image bytes. [External import](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/services/src/import/mod.rs#L214-L273) closes an open turn at a boundary or end of file as completed, losing the distinction between evidence and inference.

**Redesign.** `Host.Storage` keeps the original reference and explicit availability. `Host.Import` preserves provenance and distinguishes an unknown ending from a confirmed outcome. Show recoverable text. Surface incomplete exports and block a destructive handover until all required content is present.

**Check.** Reopen a copied profile with a missing blob, restore it and inspect the same reference. Import an interrupted Codex rollout and a fork, twice. Preserve the original record and avoid duplicate turns.

### A20 · A composer action has several definitions

[Submission](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/composer/mod.rs#L817-L869) accepts contexts that [the button](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/composer/mod.rs#L1271-L1333) may exclude. An arrow announced as Steer invokes ordinary submit. [File readiness](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/composer/components/files.rs#L409-L413) and [asynchronous images](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/composer/components/images.rs#L380-L395) have different lifetimes. [Removing a review comment](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/runtime/src/app/terminals.rs#L544-L595) uses a mutable array position. Two clients removing the same first comment can discard the next one too.

**Redesign.** `UI.Composer` derives label, hint, accessibility, keyboard and pointer behavior from one intent. `Host.Drafts` keeps stable context IDs and a revision per draft. Preserve local IME composition, pending uploads and dictation results across host echoes. Reject stale positional edits when the original item cannot be identified.

**Check.** Send only an image via button, keyboard and touch. Send text during upload, switch threads and return. Queue and steer separately. Remove a review comment concurrently and inspect the final prompt.

### A21 · Mobile selection can lose a partial result

[iOS photos](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ios/host/Sources/MobileHostServices.swift#L262-L298) and [documents](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ios/host/Sources/MobileHostServices.swift#L198-L230) aggregate errors differently. [Android](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/android/host/app/src/main/java/com/tryanks/tcode/GpuiActivity.java#L649-L660) can abort on one unreadable file. [The shared picker](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/client/src/host.rs#L316-L324) only represents one outcome per batch.

**Redesign.** `Client.Device` returns ordered item outcomes and distinguishes dismissal. A draft exposes successful, pending and failed attachments with retry or removal. No partial selection is silently sent.

**Check.** Choose two local items and an unavailable cloud document on each OS, background and resume, retry just that item, then cancel a second selection.

### A22 · Catalog equality and smoke success can mask a missing observation

[The locale check](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/i18n.rs#L366-L392) compares key paths. [The caller](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/ui/src/pull_requests/detail.rs#L1915-L1923) supplies `pr` and `number`. [English](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/locales/en.yml#L2279) and [Japanese](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/locales/ja.yml#L2279) use `pr_title`. [Simplified Chinese](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/locales/zh-CN.yml#L2272) uses `pr`. [Computer Use smoke](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/computer-use-mcp/src/lib.rs#L16-L54) can print PASS with no roots or all observations failed. [Its launcher](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/app/src/main.rs#L591-L595) returns normally even on enumeration errors.

**Redesign.** `UI.Locale` binds named semantic values to every translation. Validate both keys and interpolation contracts, including dynamic plural forms. `App.Diagnostics` reports observed, denied, unsupported and failed steps independently. Require an observation to claim one. Capture and input need separate evidence.

**Check.** Open an unavailable PR in all three languages. Exercise an allowed disposable window and a permission denial on macOS and Windows. Report exactly which operations succeeded.

## Proposed ownership and event flow

One Tcode distribution has an independent host role and window roles. The app can start its host, attach to an existing machine or serve the browser without a display. Desktop startup can launch the same executable in the host role. No second headless product is required. Every window, phone, tablet and tab is a protocol client. Losing the last view of a remote machine cannot terminate that host.

1. **Client → host.** A command carries its own request ID, host identity and delivery semantics. The authenticated connection determines the principal. Queries, subscriptions and side effects are distinct. The host enforces project, space, group and terminal ownership before executing, including work resumed later.
2. **Host → provider.** The session owner accepts or rejects a request, chooses the actual account, directory and capabilities, and submits a typed session command. All seven adapters keep their native differences. Generic ACP gets only its advertised capabilities. Only Antigravity gets the explicit synthetic operations in Principle 1.
3. **Provider → history.** Each adapter translates its own messages once into the union of agent events. Include events unique to one provider. Keep source IDs, native options, roles, exact text, tool results, errors and visible injections. The host orders records per thread and retains timestamps, origin and author. The shared fold updates timeline, plan, usage, requests and turn state. Model-facing text is never reconstructed from a localized card.
4. **Host → clients.** Project scoped snapshots, deltas, pending requests, command results and current capabilities. Attachments and large originals may be requested separately under the same principal. Reconnect by cursor with explicit fresh-snapshot recovery. Client state is keyed by host before project or thread. Only focus, presentation, local composition and device preferences belong to a view.
5. **Machine → machine.** A lead retains a reference, last known status and explicit reports. Transfer prepares the target, checks completeness, commits ownership and reconciles a lost acknowledgment before local removal. Respect separate opt-ins for outbound work, inbound work and receiving projects, including the return path for previously sent work.

### Platform and dependency decisions

- Keep application, host, adapters and tests in C#. Use the current [Fuju SDK and Fluent](https://github.com/eimsound/Fuju), theme tokens and controls first. Use [Fuju.Markdown](https://github.com/eimsound/Fuju.Toolkit) for streaming answers. Custom views should express product behavior such as a terminal grid or anchored PR diff. Keep the upstream gap process from Principle 6. Pixel equivalence is outside this review.
- Select [Tryanks.Fuju.Web](https://github.com/Tryanks/Fuju.Web) for the browser. Its [DOM browser platform](https://github.com/Tryanks/Fuju.Web/blob/3141047ab4bfbbec678e3474aea68fc7732cb320/README.md#usage-in-an-application) supports a separate client. The [remote window convenience API](https://github.com/Tryanks/Fuju.Web/blob/3141047ab4bfbbec678e3474aea68fc7732cb320/src/Tryanks.Fuju.Web/Remote/RemoteBrowserOptions.cs#L10-L44) alone cannot establish host identity, per-device grants or end-to-end transport. Require an authenticated encrypted path for remote use, revocation, and no control credential in a launch URL.
- Use iroh for native E2E connections and preserve invitation admission, keys, direct LAN access and optional Traverse. Prefer a maintained .NET binding. Keep native exceptions confined to indispensable capabilities such as the iroh transport, platform graphics and browser engines, database/codec access and OS terminals. Identify each package and purpose in the implementation record.
- Check actual package compatibility at build time. At audit time NuGet listed Fuju.Sdk and Fuju.Fluent `0.1.0-preview.18`, Tryanks.Fuju.Web `0.1.0-preview.6`, Fuju.Markdown `0.1.0-preview.3` and Fuju.WebView `0.1.0-preview.11`. The latter packages declare different Fuju dependency baselines. Listing versions establishes no runtime compatibility.

### Continuity and evidence

Retain v38 message shapes, published profile paths and legacy import wherever possible. Preserve the previous data directory, v1 and v3 store layouts, journals, codec dictionaries, blob references, models, machine identities and pending work. Use a backup and a restartable import without overwriting an unreadable source. A new or unknown format must surface a recovery path. Changes to the security of browser transport need explicit setup guidance. Protocol versioning follows Principle 9.

This audit used the two pinned trees, their histories, selected tests and source-to-caller traces. It is an architecture review, not a line-by-line certification of every path. On Debian 13 x64, `cargo test --locked -p tcode-protocol -p tcode-core` passed 12 protocol and 92 core tests. `cargo test --locked -p agent -p tcode-client --lib` passed 263 agent and 26 client tests. The protocol suite also passed without default features. Running both core and protocol tests without defaults failed to compile three core test sites using the process-only `SessionMeta::new`. See [settings](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/core/src/settings.rs#L1588), [settlement](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/core/src/settlement.rs#L425), [sorting](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/core/src/thread_sort.rs#L294) and [the constructor](https://github.com/Tryanks/tcode/blob/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8/crates/core/src/project.rs#L305-L307). No tests were edited to make that configuration pass.

These checks establish selected baseline contracts. The [feature map](feature-map.md) tracks implementation and real-environment evidence separately. The current [maintainer review](https://github.com/Tryanks/tcode/pull/1250#pullrequestreview-6326912375) requests continuing on the same PR with no interim approval gate.

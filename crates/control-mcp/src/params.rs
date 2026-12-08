//! One parameter struct per `tcode_control` tool, shared by the MCP server and the
//! runtime that answers it, plus the shapes the tools have in common.

use serde::{Deserialize, Serialize};
use tcode_core::control::{ControlScope, SelfSettleWhen, WatchEvent};

/// `"<thread_id>#<position>"`: the thread and the position of one stored entry.
pub fn parse_anchor(anchor: &str) -> Option<(&str, u64)> {
    let (thread_id, position) = anchor.rsplit_once('#')?;
    if thread_id.is_empty() {
        return None;
    }
    Some((thread_id, position.parse().ok()?))
}

macro_rules! param_types {
    () => {};
    ($(#[$m:meta])* struct $n:ident $(@$f:ident)* { $($b:tt)* } $($r:tt)*) => {
        param_types!(@flags struct [$(#[$m])*] $n [] [] [] ($($f)*) { $($b)* });
        param_types!($($r)*);
    };
    ($(#[$m:meta])* enum $n:ident $(@$f:ident)* { $($b:tt)* } $($r:tt)*) => {
        param_types!(@flags enum [$(#[$m])*] $n [] [] [] ($($f)*) { $($b)* });
        param_types!($($r)*);
    };

    (@flags $k:ident $m:tt $n:ident [$($d:ident,)*] $sch:tt $cat:tt (copy $($f:ident)*) $b:tt) => {
        param_types!(@flags $k $m $n [$($d,)* Copy,] $sch $cat ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $n:ident [$($d:ident,)*] $sch:tt $cat:tt (default $($f:ident)*) $b:tt) => {
        param_types!(@flags $k $m $n [$($d,)* Default,] $sch $cat ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $n:ident $d:tt [] $cat:tt (schema $($f:ident)*) $b:tt) => {
        param_types!(@flags $k $m $n $d [schema] $cat ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $n:ident $d:tt $sch:tt [] (snake $($f:ident)*) $b:tt) => {
        param_types!(@flags $k $m $n $d $sch [#[serde(rename_all = "snake_case")]] ($($f)*) $b);
    };
    (@flags $k:ident $m:tt $n:ident [$($d:ident,)*] [schema] $cat:tt () $b:tt) => {
        param_types!(@start $k $m [#[derive(Debug, Clone, $($d,)* PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]] $cat $n $b);
    };
    (@flags $k:ident $m:tt $n:ident [$($d:ident,)*] [] $cat:tt () $b:tt) => {
        param_types!(@start $k $m [#[derive(Debug, Clone, $($d,)* PartialEq, Eq, Serialize, Deserialize)]] $cat $n $b);
    };

    (@start struct $m:tt $der:tt $cat:tt $n:ident { $($b:tt)* }) => {
        param_types!(@fields $m $der $cat $n [] $($b)*);
    };
    (@start enum [$(#[$m:meta])*] [$(#[$der:meta])*] [$(#[$cat:meta])*] $n:ident { $($b:tt)* }) => {
        $(#[$m])* $(#[$der])* $(#[$cat])* pub enum $n { $($b)* }
    };

    (@fields [$(#[$m:meta])*] [$(#[$der:meta])*] [$(#[$cat:meta])*] $n:ident [$($acc:tt)*]) => {
        $(#[$m])* $(#[$der])* $(#[$cat])* pub struct $n { $($acc)* }
    };
    (@fields $m:tt $der:tt $cat:tt $n:ident [$($acc:tt)*] $(#[$fm:meta])* ? $fn:ident : $ft:ty => $desc:expr $(, $($r:tt)*)?) => {
        param_types!(@fields $m $der $cat $n [
            $($acc)* $(#[$fm])* #[serde(default)] #[schemars(description = $desc)] pub $fn: Option<$ft>,
        ] $($($r)*)?);
    };
    (@fields $m:tt $der:tt $cat:tt $n:ident [$($acc:tt)*] $(#[$fm:meta])* $fn:ident : $ft:ty => $desc:expr $(, $($r:tt)*)?) => {
        param_types!(@fields $m $der $cat $n [
            $($acc)* $(#[$fm])* #[schemars(description = $desc)] pub $fn: $ft,
        ] $($($r)*)?);
    };
    (@fields $m:tt $der:tt $cat:tt $n:ident [$($acc:tt)*] $(#[$fm:meta])* ? $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        param_types!(@fields $m $der $cat $n [
            $($acc)* $(#[$fm])* #[serde(default, skip_serializing_if = "Option::is_none")] pub $fn: Option<$ft>,
        ] $($($r)*)?);
    };
    (@fields $m:tt $der:tt $cat:tt $n:ident [$($acc:tt)*] $(#[$fm:meta])* ! $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        param_types!(@fields $m $der $cat $n [
            $($acc)* $(#[$fm])* #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub $fn: $ft,
        ] $($($r)*)?);
    };
    (@fields $m:tt $der:tt $cat:tt $n:ident [$($acc:tt)*] $(#[$fm:meta])* $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        param_types!(@fields $m $der $cat $n [
            $($acc)* $(#[$fm])* pub $fn: $ft,
        ] $($($r)*)?);
    };
}

const SCOPE: &str = "Which projects the call covers: the caller's own (project), named ones ({\"projects\": [ids]}) or the whole host (host). Omit for the caller's own project.";
const MACHINE: &str = "Another machine of this machine's group, by the id list_machines gives, to run the call there: the thread, project and anchor ids it names are that machine's, and the answer names the machine. There you reach its projects and models, and of its threads only those this machine started there. Omit for this machine.";

/// A tool's parameters with the machine of the group the call is for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OnMachine<P> {
    #[serde(default)]
    #[schemars(description = MACHINE)]
    pub machine: Option<String>,
    #[serde(flatten)]
    pub params: P,
}

param_types! {
    /// A precondition on the target; an item whose target no longer matches is skipped as
    /// `changed_since_preview`.
    struct Expect @default @schema {
        ? last_activity_at: u64 => "The target's last_activity_at (unix ms) as previously read.",
        ? max_position: u64 => "The highest entry position previously read in the target.",
        ? state: String => "The target's state as previously read, for example settled.",
    }
    enum Outcome @copy @schema @snake { Applied, WouldApply, Skipped, Failed }
    /// One item of a batch answer, in input order.
    struct BatchResult @schema { target: String, outcome: Outcome, ? reason: String, ? side_effects: Vec<String> }
    enum ThreadState @copy @schema @snake { Active, Settled, Archived }
    /// Kinds of stored items a search may be limited to.
    enum ItemKind @copy @schema @snake { UserMessage, AssistantMessage, Reasoning, Command, FileChange, ToolCall, Subagent, ImageRead, WebSearch, Steer, Other }
    struct ListMachinesParams @default @schema {}
    struct ListProjectsParams @default @schema {}
    struct ListThreadsParams @default @schema {
        ? scope: ControlScope => SCOPE,
        ? states: Vec<ThreadState> => "Only threads in these states; omit for active and settled.",
        ? follow_up: bool => "Only threads on (true) or off (false) the Follow-up list.",
        ? active_since: u64 => "Only threads active at or after this unix time in ms.",
        ? active_before: u64 => "Only threads active before this unix time in ms.",
        ? title_query: String => "Case-insensitive substring the title must contain.",
        ? include_children: bool => "Include orchestrated child threads and subagent mirrors.",
        ? include_worktree: bool => "Include each thread's cwd, worktree kind and live dirty state (slower).",
        ? limit: u32 => "Page size; the host caps it.",
        ? cursor: String => "The cursor a previous page returned.",
    }
    struct GetThreadParams @default @schema { thread_id: String => "The thread id." }
    struct SearchParams @default @schema {
        query: String => "Substring to find; a paraphrase will not match, so rephrase and filter.",
        ? scope: ControlScope => SCOPE,
        ? thread_ids: Vec<String> => "Only these threads. A thread named here is searched wherever it is, whatever the scope.",
        ? kinds: Vec<ItemKind> => "Only items of these kinds. subagent, image_read, web_search and other are indexed as one kind, so naming any of them matches all four; reasoning is not indexed.",
        ? limit: u32 => "Page size; the host caps it.",
        ? cursor: String => "The cursor a previous page returned.",
    }
    struct PositionRange @default @schema {
        from: u64 => "First position, inclusive.",
        to: u64 => "Last position, exclusive.",
    }
    enum OutlineLevel @copy @schema @snake {
        /// Per turn: time, the start of the user message, the first lines and headings of the
        /// assistant's reply, commits and pull requests, markers.
        Coarse,
        /// Coarse plus the tools, files, commands with exit codes and errors of each turn.
        Turns,
        /// Turns plus display segments inside long autonomous turns.
        Segments,
    }
    struct OutlineParams @default @schema {
        thread_id: String => "The thread id.",
        ? level: OutlineLevel => "Detail; default turns. A very large thread answers coarser and newest first whatever is asked.",
        ? range: PositionRange => "Only entries within this position range.",
    }
    struct ReadParams @default @schema {
        ? anchors: Vec<String> => "Anchors (\"<thread_id>#<position>\") of the entries to read.",
        ? from: String => "Instead of anchors: the first anchor of a contiguous range.",
        ? to: String => "The last anchor of the range, inclusive; same thread as from.",
        ? cursor: String => "Instead of anchors or a range: the cursor a truncated entry returned, to continue its text.",
        ? max_bytes: u64 => "Response budget in bytes; default 32 KiB, capped at 64 KiB.",
    }
    struct SearchInItemParams @default @schema {
        anchor: String => "The anchor of the tool call or command whose full output to search.",
        query: String => "Substring to find in the output.",
        ? context_lines: u32 => "Lines of context around each match; default 2, at most 10.",
    }
    struct FileHistoryParams @default @schema {
        thread_id: String => "The thread id.",
        path: String => "The file path, as the thread's edits name it or relative to the project root.",
    }
    enum GitWhat @copy @schema @snake { Status, Diff, Branches }
    struct GetGitParams @schema {
        ? thread_id: String => "The thread whose checkout to read (its worktree when it has one).",
        ? project_id: String => "Instead of a thread: the project whose root checkout to read.",
        what: GitWhat => "What to read.",
    }
    struct GetPullRequestParams @default @schema {
        thread_id: String => "The thread the pull request is linked to.",
        key: String => "The pull request's key as get_thread lists it, or its URL.",
    }
    struct ListProvidersParams @default @schema {}
    struct GetSettingsParams @default @schema { ? keys: Vec<String> => "Top-level settings keys to return; omit for all." }
    struct ReadTerminalParams @default @schema { terminal_id: u64 => "The terminal id, as get_thread lists it." }
    struct ReviewCandidatesParams @default @schema {
        ? scope: ControlScope => SCOPE,
        ? since: u64 => "Settled threads are included only when active at or after this unix time in ms; omit for the last seven days.",
    }
    enum ThreadOp @schema @snake { Settle, Unsettle, Archive, Unarchive, Pin, Unpin, Rename { title: String }, MarkRead, MarkUnread, FollowUp { on: bool, note: Option<String> }, Park { on: bool }, Keep { on: bool } }
    struct ThreadChange @schema {
        thread_id: String => "The thread id.",
        op: ThreadOp => "One of settle, unsettle, archive, unarchive, pin, unpin, {\"rename\": {\"title\"}}, mark_read, mark_unread, {\"follow_up\": {\"on\", \"note\"?}}, {\"park\": {\"on\"}}, {\"keep\": {\"on\"}}.",
        ? expect: Expect => "Skip this item as changed_since_preview when the thread no longer matches.",
    }
    struct UpdateThreadsParams @schema {
        changes: Vec<ThreadChange> => "The changes, applied in order; one result per change.",
        ? dry_run: bool => "Report would_apply and the side effects without changing anything.",
    }
    struct SettleSelfParams @schema {
        when: SelfSettleWhen => "end_of_turn, {\"pr_merged\": {\"url\"}} or {\"pr_closed\": {\"url\"}}: when this thread settles.",
        consent_quote: String => "The user's words, quoted verbatim, that consent to this thread settling itself.",
    }
    enum Workspace @copy @schema @snake { Local, Worktree }
    struct StartThreadParams @schema {
        ? project_id: String => "The project the thread belongs to; omit for this thread's project.",
        ? cwd: String => "Working directory relative to the project root, inside it; default the project root, or this thread's own directory for a subagent in this thread's project.",
        ? workspace: Workspace => "local (the checkout) or worktree. worktree is only for a subagent: when its directory is a Git repository root it runs on branch tcode/<thread-id> in a dedicated worktree, and the response names the path and branch; when no worktree can be made the call fails and no thread starts. Omitted, a subagent follows Settings → Control subagent worktree isolation and any other thread is local.",
        ? subagent: bool => "Start the thread as this thread's subagent (default false): a child shown in this thread's Subagents view, whose report_result reaches you as a message when its turn ends, as do its approval requests and questions. Each message you send it opens a new report it owes you; settle it with update_threads once you accept the result.",
        provider: String => "Provider name as list_providers lists it, for example claude, codex or acp.",
        ? acp_agent: String => "Installed ACP agent id from list_providers' acp_agents (for example gemini); required when provider is acp and refused for native providers.",
        ? model: String => "Model id from list_providers; omit for the provider's default. Refused when provider is acp; pass options: {\"acp:model\": \"...\"} instead.",
        ? profile: String => "Provider profile id from list_providers; omit for the built-in profile.",
        ? options: serde_json::Map<String, serde_json::Value> => "Provider option id → value, as list_providers describes them (for acp, pass acp:model for the model and acp:cfg:<id> for agent config options). The permission mode is not settable: the project's default applies, or for a subagent the one Settings → Control subagent approvals chooses.",
        ? title: String => "Thread title; omit to let Tcode title it.",
        message: String => "The first message of the thread, sent as from this thread (origin agent).",
        ? attachments: Vec<String> => "Image paths already in a thread's attachments folder.",
        request_id: String => "Idempotency key, stored on the thread: a retry after a failure or restart returns the same thread.",
    }
    struct StartThreadOnMachineParams @schema {
        machine: String => "The machine of the group to start it on, by the id list_machines gives.",
        project_id: String => "A project on that machine, as list_projects with that machine lists it.",
        ? cwd: String => "Working directory relative to the project root on that machine, inside it; default the root.",
        ? workspace: Workspace => "local (the checkout) or worktree, as for start_thread: worktree only for a subagent; omitted, a subagent follows that machine's subagent worktree isolation.",
        ? subagent: bool => "Start the thread as this thread's subagent (default false): its report_result, approval requests and questions reach you as messages here; it is an ordinary thread on that machine.",
        provider: String => "Provider name as list_providers with that machine lists it, for example claude, codex or acp.",
        ? acp_agent: String => "Installed ACP agent id on that machine; only when provider is acp.",
        ? model: String => "Model id from list_providers with that machine; omit for the provider's default. Refused when provider is acp.",
        ? profile: String => "Provider profile id from list_providers with that machine.",
        ? options: serde_json::Map<String, serde_json::Value> => "Provider option id → value, as list_providers with that machine describes them; never the permission mode.",
        ? title: String => "Thread title; omit to let that machine title it.",
        message: String => "The first message of the thread, sent as from this thread (origin agent).",
        request_id: String => "Idempotency key: a retry with the same key returns the same thread and starts nothing.",
    }
}

impl StartThreadOnMachineParams {
    /// What the other machine's `start_thread` is asked.
    pub fn start_thread(self) -> StartThreadParams {
        StartThreadParams {
            project_id: Some(self.project_id),
            cwd: self.cwd,
            workspace: self.workspace,
            subagent: self.subagent,
            provider: self.provider,
            acp_agent: self.acp_agent,
            model: self.model,
            profile: self.profile,
            options: self.options,
            title: self.title,
            message: self.message,
            attachments: None,
            request_id: self.request_id,
        }
    }
}

param_types! {
    enum SendMode @schema @snake { Queue, Steer, Schedule { at: u64 } }
    struct SendMessageParams @schema {
        thread_ids: Vec<String> => "The threads to send to; one result per thread.",
        text: String => "The message text.",
        mode: SendMode => "queue (after the running turn), steer (into the running turn, else queued) or {\"schedule\": {\"at\": unix_secs}}.",
        ? attachments: Vec<String> => "Image paths already in a thread's attachments folder.",
        ? request_id: String => "Idempotency key: a retry with the same key does not send twice.",
    }
    enum RunOp @schema @snake { Interrupt, Retry { turn: String }, Compact, SetModel { model: String }, SetOption { id: String, value: serde_json::Value }, Fork, ForkAt { turn: usize }, SteerQueued { id: u64 }, DropQueued { id: u64 }, Cancel }
    struct RunChange @schema {
        thread_id: String => "The thread id.",
        op: RunOp => "One of interrupt, {\"retry\": {\"turn\"}}, compact, {\"set_model\": {\"model\"}} (a model of the thread's own provider and profile), {\"set_option\": {\"id\", \"value\"}}, fork, {\"fork_at\": {\"turn\"}} (a new thread holding everything through that finished turn, answer included, as outline numbers them, where the provider of the thread forks at a turn), {\"steer_queued\": {\"id\"}}, {\"drop_queued\": {\"id\"}}, or cancel (your own subagent only: stop it and drop its queue without delivering its result).",
    }
    struct ControlThreadParams @schema {
        changes: Vec<RunChange> => "The changes, applied in order; one result per change.",
        ? request_id: String => "Idempotency key.",
    }
    enum PullRequestOp @schema @snake { Link, Unlink, Watch, Unwatch, Refresh, Comment { body: String }, Reply { review_thread_id: String, body: String }, Resolve { review_thread_id: String } }
    struct PullRequestParams @schema {
        thread_id: String => "The thread the pull request is or becomes linked to.",
        ? key: String => "The pull request's key as get_thread lists it.",
        ? reference: String => "Instead of key: a pull request URL or owner/repo#number, required for link.",
        op: PullRequestOp => "link, unlink, watch, unwatch, refresh, or a write: {\"comment\": {\"body\"}}, {\"reply\": {\"review_thread_id\", \"body\"}} (a reply in a review comment thread), {\"resolve\": {\"review_thread_id\"}}.",
    }
    enum GitOp @schema @snake { CheckoutBranch { branch: String }, Commit { message: String, included: Option<Vec<String>> }, Push, Pull, CommitPush { message: String, included: Option<Vec<String>> }, PublishBranch, MergeWorktree }
    struct GitParams @schema {
        thread_id: String => "The thread whose checkout to act in.",
        op: GitOp => "{\"checkout_branch\": {\"branch\"}}, {\"commit\": {\"message\", \"included\"?}}, push, pull, {\"commit_push\": {\"message\", \"included\"?}}, publish_branch or merge_worktree.",
    }
    struct CreateProjectParams @schema { root: String => "Absolute path of an existing directory on the host." }
    struct MoveThreadParams @schema {
        thread_id: String => "The thread to move; your own thread id moves this thread.",
        project_id: String => "The project to move it into, from list_projects or create_project.",
        ? cwd: String => "Working directory relative to the project root, which it must stay inside; the root when absent.",
        ? request_id: String => "Idempotency key.",
    }
    struct NotifyWhenParams @schema {
        thread_ids: Vec<String> => "The threads to watch.",
        events: Vec<WatchEvent> => "Events that wake this thread: idle, turn_completed, needs_input, needs_approval, settled, pr_changed.",
        ? request_id: String => "Idempotency key.",
    }
    struct CancelNotifyParams @schema { ids: Vec<String> => "Watch ids notify_when returned." }
    struct RespondInputParams @schema {
        thread_id: String => "The thread with the pending user-input request.",
        ? question_id: String => "The request id as get_thread lists it; omit for the only pending one.",
        answers: serde_json::Map<String, serde_json::Value> => "Answers keyed by question id, as the request defines them.",
    }
    struct RespondApprovalParams @schema {
        thread_id: String => "Your subagent with the pending approval.",
        ? approval_id: String => "The approval id from the approval message or get_thread; omit when the subagent has exactly one pending approval.",
        ? option: String => "Exact native option id from the approval message. Supply option or cancel: true, never both.",
        #[serde(default)] cancel: bool => "Cancel the request the provider's native way. Supply cancel: true or option, never both.",
    }
    struct ReportResultParams @schema { text: String => "The complete final report, verbatim. Do not summarize or truncate; this exact text is what the thread that started you receives." }
    enum TerminalOp @schema @snake { Open, Input { terminal_id: u64, text: String }, Close { terminal_id: u64 } }
    struct TerminalParams @schema {
        thread_id: String => "The thread whose terminal panel to act in.",
        op: TerminalOp => "open, {\"input\": {\"terminal_id\", \"text\"}} or {\"close\": {\"terminal_id\"}}.",
    }
    struct DeleteThreadsParams @schema {
        thread_ids: Vec<String> => "The threads to delete; descendants go with them.",
        ? remove_worktree: bool => "Also remove each thread's dedicated worktree.",
        ? dry_run: bool => "Report what would be deleted and delete nothing.",
    }
    enum RewindScope @copy @schema @snake { Files, Conversation, FilesAndConversation }
    struct RewindParams @schema {
        thread_id: String => "The thread to rewind.",
        turn: usize => "The turn number to rewind to, as outline lists it.",
        mode: RewindScope => "files, conversation or files_and_conversation: what the provider restores.",
    }
    struct PatchSettingsParams @schema { patch: serde_json::Value => "A settings patch as {\"type\": <patch>, \"content\": <value>}, as get_settings shows the fields. Credentials, hosting, whether threads are given tcode_control and the settlement automation tier are always refused." }
    struct SetModelGuideParams @schema { guide: String => "The guide, in English: what work to give the model and what to keep from it, how to brief it, which options to start it with, and the sources it rests on." }
}

// ---- observe responses ----

/// The keys `get_thread` and `review_candidates` name in a settlement explanation, one per
/// fact that keeps automatic settlement from applying.
pub mod settlement_reason {
    pub const ARCHIVED: &str = "archived";
    pub const SETTLED: &str = "settled";
    /// `settled_override` is Active: left by an unsettle or by pinning a settled thread.
    pub const OVERRIDE_ACTIVE: &str = "override_active";
    /// The per-thread auto-settle toggle is off ("keep").
    pub const KEEP: &str = "keep";
    pub const PINNED: &str = "pinned";
    pub const ORCHESTRATE_CHILD: &str = "orchestrate_child";
    pub const AUTOMATION_OFF: &str = "automation_off";
    pub const AUTOMATION_SUGGEST_ONLY: &str = "automation_suggest_only";
    pub const FOLLOW_UP: &str = "follow_up";
    pub const PARKED: &str = "parked";
    /// The user dismissed a settle suggestion and nothing happened in the thread since.
    pub const SUGGESTION_DISMISSED: &str = "suggestion_dismissed";
    pub const PENDING_AGENT_MESSAGE: &str = "pending_agent_message";
    pub const PENDING_APPROVAL: &str = "pending_approval";
    pub const PENDING_INPUT: &str = "pending_input";
    pub const LIVE_RUN: &str = "live_run";
    pub const BACKGROUND_WORK: &str = "background_work";
    pub const UNSETTLED_CHILDREN: &str = "unsettled_children";
    pub const PULL_REQUEST_WATCHES: &str = "pull_request_watches";
    pub const PENDING_HUMAN_MESSAGE: &str = "pending_human_message";
    pub const SCHEDULED_WAKE: &str = "scheduled_wake";
    /// No inactivity rule applies (the settings turn it off) and no linked pull request ended.
    pub const TIME_RULE_OFF: &str = "time_rule_off";
    /// As [`TIME_RULE_OFF`], turned off by the thread's project override.
    pub const PROJECT_TIME_RULE_OFF: &str = "project_time_rule_off";
    /// The host has not loaded the thread's activity yet.
    pub const ACTIVITY_UNKNOWN: &str = "activity_unknown";
}

// operate responses

param_types! {
    struct StartThreadResponse {
        thread_id: String,
        /// False when an earlier call with the same `request_id` already started it.
        created: bool,
        title: String,
        cwd: String,
        ! subagent: bool,
        /// The branch of a subagent's dedicated worktree, whose path is `cwd`.
        ? worktree_branch: String,
    }
    struct BatchResponse { results: Vec<BatchResult> }
    /// One `control_thread` change; a fork names the thread it created.
    struct RunResult { #[serde(flatten)] result: BatchResult, ? new_thread_id: String }
    struct ControlThreadResponse { results: Vec<RunResult> }
    /// The outcome of one `git` or `pull_request` call, with what the host reported.
    struct ActionResponse { thread_id: String, outcome: Outcome, ? reason: String, ? output: serde_json::Value }
    struct CreateProjectResponse {
        project_id: String,
        name: String,
        root: String,
        /// False when a project already covered the root.
        created: bool,
    }
    struct MoveThreadResponse { thread_id: String, project_id: String, project_name: String, cwd: String }
}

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

const SCOPE: &str = "\"project\" (yours, the default here), {\"projects\": [ids]}, or \"host\" (the default on another machine).";
const MACHINE: &str = "Target machine id from list_machines; omit for this machine.";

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
        ? last_activity_at: u64 => "As last read (unix ms).",
        ? max_position: u64 => "The as_of position outline or read returned.",
        ? state: String => "As last read, e.g. settled.",
    }
    enum Outcome @copy @schema @snake { Applied, WouldApply, Skipped, Failed }
    /// One item of a batch answer, in input order.
    struct BatchResult @schema { target: String, outcome: Outcome, ? reason: String, ? side_effects: Vec<String> }
    enum ThreadState @copy @schema @snake { Active, Settled, Archived }
    /// Kinds of stored items a search may be limited to.
    enum ItemKind @copy @schema @snake { UserMessage, AssistantMessage, Reasoning, #[serde(alias = "command_execution")] Command, FileChange, ToolCall, Subagent, ImageRead, WebSearch, Steer, Other }
    struct ListMachinesParams @default @schema {}
    struct ListProjectsParams @default @schema {}
    struct ListThreadsParams @default @schema {
        ? scope: ControlScope => SCOPE,
        ? states: Vec<ThreadState> => "Default: active and settled.",
        ? follow_up: bool => "On (true) or off (false) the Follow-up list.",
        ? active_since: u64 => "Unix ms, inclusive.",
        ? active_before: u64 => "Unix ms, exclusive.",
        ? title_query: String => "Case-insensitive substring.",
        ? include_children: bool => "Include orchestrated child threads and subagent mirrors.",
        ? include_worktree: bool => "Adds cwd, worktree kind and live dirty state (slower).",
        ? limit: u32 => "Page size.",
        ? cursor: String => "From the previous page.",
    }
    struct GetThreadParams @default @schema { thread_id: String }
    struct SearchParams @default @schema {
        query: String => "Literal substring. Rephrase and filter if unmatched.",
        ? scope: ControlScope => SCOPE,
        ? thread_ids: Vec<String> => "Only these threads, whatever the scope.",
        ? kinds: Vec<ItemKind> => "subagent, image_read, web_search and other are one kind: naming any matches all four.",
        ? limit: u32 => "Page size: default 20, at most 50.",
        ? cursor: String => "From the previous page.",
    }
    struct PositionRange @default @schema {
        from: u64 => "Inclusive.",
        to: u64 => "Exclusive.",
    }
    enum OutlineLevel @copy @schema @snake {
        /// User message start, reply head and headings, commits, PRs.
        Coarse,
        /// Coarse plus tools, files, commands and errors.
        Turns,
        /// Long turns split into segments, which then hold the tools, files, commands and errors.
        Segments,
    }
    struct OutlineParams @default @schema {
        thread_id: String,
        ? level: OutlineLevel => "Default: turns. Very large threads answer coarser and omit the oldest turns.",
        ? range: PositionRange => "Only these entry positions.",
    }
    struct ReadParams @default @schema {
        ? anchors: Vec<String> => "Each \"<thread_id>#<position>\".",
        ? from: String => "Instead of anchors: first anchor of a range.",
        ? to: String => "Inclusive end anchor, same thread as from.",
        ? cursor: String => "Continue truncated text with its cursor instead of anchors or range.",
        ? max_bytes: u64 => "Response budget in bytes: at most 32 KiB, the default.",
    }
    struct SearchInItemParams @default @schema {
        anchor: String => "Anchor of the entry.",
        query: String => "Substring to find.",
        ? context_lines: u32 => "Default 2, at most 10.",
    }
    struct FileHistoryParams @default @schema {
        thread_id: String,
        path: String => "Path as edited or relative to project root.",
    }
    enum GitWhat @copy @schema @snake { Status, Diff, Branches }
    struct GetGitParams @schema {
        ? thread_id: String => "Reads its worktree when it has one.",
        ? project_id: String => "Project root checkout instead of thread.",
        what: GitWhat,
    }
    struct GetPullRequestParams @default @schema {
        thread_id: String,
        key: String => "PR key from get_thread or URL.",
    }
    struct ListProvidersParams @default @schema {}
    struct GetSettingsParams @default @schema { ? keys: Vec<String> => "Default: all." }
    struct ReviewCandidatesParams @default @schema {
        ? scope: ControlScope => SCOPE,
        ? since: u64 => "Unix ms: include settled threads active since then; default: the last seven days.",
    }
    enum ThreadOp @schema @snake { Settle, Unsettle, Archive, Unarchive, Pin, Unpin, Rename { title: String }, MarkRead, MarkUnread, FollowUp { on: bool, note: Option<String> }, Park { on: bool }, Keep { on: bool } }
    struct ThreadChange @schema {
        thread_id: String,
        op: ThreadOp => "One of settle, unsettle, archive, unarchive, pin, unpin, {\"rename\": {\"title\"}}, mark_read, mark_unread, {\"follow_up\": {\"on\", \"note\"?}}, {\"park\": {\"on\"}}, {\"keep\": {\"on\"}}.",
        ? expect: Expect => "Skip this item as changed_since_preview when the thread no longer matches.",
    }
    struct UpdateThreadsParams @schema {
        changes: Vec<ThreadChange> => "Applied in order; one result per change.",
        ? dry_run: bool => "Change nothing; lists side effects of settle and unsettle only.",
    }
    struct SettleSelfParams @schema {
        when: SelfSettleWhen => "end_of_turn, or with consent_quote also {\"pr_merged\": {\"url\"}} or {\"pr_closed\": {\"url\"}}.",
        ? consent_quote: String => "The user's words, quoted verbatim, that ask this thread to settle itself. Omit when it is your own judgment that the work has reached its end.",
    }
    enum Workspace @copy @schema @snake { Local, Worktree }
    struct StartThreadParams @schema {
        ? project_id: String => "Default: this thread's project.",
        ? cwd: String => "Relative cwd inside the project root.",
        ? workspace: Workspace => "local or worktree (subagents only; defaults to local, or subagent worktree isolation setting).",
        ? subagent: bool => "Start as this thread's subagent (default false).",
        ? provider: String => "Provider id from list_providers (e.g. claude, codex, acp); omit only with collaboration.",
        ? acp_agent: String => "ACP agent id from list_providers; required only for provider=acp.",
        ? model: String => "Model id from list_providers (omit for default; refused for acp).",
        ? profile: String => "Profile id from list_providers; omit for built-in.",
        ? collaboration: String => "Collaboration id from get_settings; omit provider, model and profile. The new thread runs as its lead and starts its collaborators as subagents; one of kind dual starts none, its two models take turns in that thread.",
        ? options: serde_json::Map<String, serde_json::Value> => "Provider options map (e.g. reasoningEffort; acp:model / acp:cfg:<id> for acp). Permission mode is refused.",
        ? title: String => "Thread title; omit to auto-title.",
        message: String,
        ? attachments: Vec<String> => "Image paths already inside a thread's attachments folder.",
        request_id: String => "Same request_id reuses the existing start even across host restarts.",
    }
    struct StartThreadOnMachineParams @schema {
        machine: String => "Target machine id from list_machines.",
        project_id: String => "Project id on that machine from list_projects.",
        ? cwd: String => "Relative cwd inside the project root.",
        ? workspace: Workspace => "local or worktree (subagents only).",
        ? subagent: bool => "Start as this thread's subagent (default false).",
        ? provider: String => "Provider id from list_providers on that machine; omit only with collaboration.",
        ? acp_agent: String => "ACP agent id on that machine; only for provider=acp.",
        ? model: String => "Model id from list_providers on that machine (refused for acp).",
        ? profile: String => "Profile id on that machine.",
        ? collaboration: String => "Collaboration id on that machine; omit provider, model, profile and subagent. The new thread leads it there.",
        ? options: serde_json::Map<String, serde_json::Value> => "Provider options map (never permission mode).",
        ? title: String => "Thread title; omit to auto-title.",
        message: String => "First message text.",
        ? attachments: Vec<String> => "Image paths already in a thread's attachments folder on this machine; sent with the message.",
        request_id: String => "Idempotency key for safe retries.",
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
            collaboration: self.collaboration,
            options: self.options,
            title: self.title,
            message: self.message,
            attachments: self.attachments,
            request_id: self.request_id,
        }
    }
}

param_types! {
    enum SendMode @schema @snake { Queue, Steer, Schedule { at: u64 } }
    struct SendMessageParams @schema {
        thread_ids: Vec<String>,
        text: String,
        ? mode: SendMode => "Default or \"steer\" joins the running turn or starts one. \"queue\" waits for turn end. {\"schedule\": {\"at\": unix_secs}} delivers then.",
        ? attachments: Vec<String> => "Image paths already in a thread's attachments folder.",
        ? request_id: String => "Idempotency key.",
    }
    enum RunOp @schema @snake { Interrupt, Retry { turn: String }, Compact, SetModel { model: String }, SetOption { id: String, value: serde_json::Value }, Fork, ForkAt { turn: usize }, SteerQueued { id: u64 }, DropQueued { id: u64 }, Cancel }
    struct RunChange @schema {
        thread_id: String,
        op: RunOp => "interrupt, {\"retry\":{\"turn\"}}, compact, {\"set_model\":{\"model\"}}, {\"set_option\":{\"id\",\"value\"}}, fork, {\"fork_at\":{\"turn\"}}, {\"steer_queued\":{\"id\"}}, {\"drop_queued\":{\"id\"}}, or cancel.",
    }
    struct ControlThreadParams @schema {
        changes: Vec<RunChange> => "Applied in order; one result per change.",
        ? request_id: String => "Idempotency key.",
    }
    enum PullRequestOp @schema @snake { Link, Unlink, Watch, Unwatch, Refresh, Comment { body: String }, Reply { review_thread_id: String, body: String }, Resolve { review_thread_id: String } }
    struct PullRequestParams @schema {
        thread_id: String,
        ? key: String => "As get_thread lists it.",
        ? reference: String => "Instead of key: PR URL or owner/repo#number; required for link.",
        op: PullRequestOp => "link, unlink, watch, unwatch, refresh, or a write: {\"comment\": {\"body\"}}, {\"reply\": {\"review_thread_id\", \"body\"}}, {\"resolve\": {\"review_thread_id\"}}.",
    }
    enum GitOp @schema @snake { CheckoutBranch { branch: String }, Commit { message: String, included: Option<Vec<String>> }, Push, Pull, CommitPush { message: String, included: Option<Vec<String>> }, PublishBranch, MergeWorktree }
    struct GitParams @schema {
        thread_id: String,
        op: GitOp => "{\"checkout_branch\": {\"branch\"}}, {\"commit\": {\"message\", \"included\"?}}, push, pull, {\"commit_push\": {\"message\", \"included\"?}}, publish_branch or merge_worktree.",
    }
    struct CreateProjectParams @schema { root: String => "Absolute path." }
    struct MoveThreadParams @schema {
        thread_id: String,
        project_id: String => "From list_projects or create_project.",
        ? cwd: String => "Relative cwd confined to project root (default root).",
        ? request_id: String => "Idempotency key.",
    }
    struct NotifyWhenParams @schema {
        thread_ids: Vec<String>,
        events: Vec<WatchEvent>,
        ? request_id: String => "Idempotency key.",
    }
    struct CancelNotifyParams @schema { ids: Vec<String> => "Watch ids notify_when returned." }
    struct RespondInputParams @schema {
        thread_id: String,
        ? question_id: String => "The request id as get_thread lists it; omit for the only pending one.",
        answers: serde_json::Map<String, serde_json::Value>,
    }
    struct RespondApprovalParams @schema {
        thread_id: String,
        ? approval_id: String => "From the approval message or get_thread; omit when only one is pending.",
        ? option: String => "Exact native option id from the approval message.",
        #[serde(default)] cancel: bool => "Cancel the request the provider's native way.",
    }
    struct ReportResultParams @schema { text: String => "The complete report, not a summary: your lead receives exactly this text." }
    struct DeleteThreadsParams @schema {
        thread_ids: Vec<String>,
        ? remove_worktree: bool => "Also remove each thread's worktree unless another thread shares it.",
        ? dry_run: bool => "Report what would be deleted and delete nothing.",
    }
    enum RewindScope @copy @schema @snake { Files, Conversation, FilesAndConversation }
    struct RewindParams @schema {
        thread_id: String,
        turn: usize => "First turn to undo, as outline numbers it.",
        mode: RewindScope => "files, conversation or files_and_conversation.",
    }
    struct PatchSettingsParams @schema { patch: serde_json::Value => "Settings patch as {\"type\": <patch>, \"content\": <value>}." }
    struct SetTitleParams @schema { title: String => "At most 40 characters." }
    struct HandOverParams @schema { note: String => "What the other model needs to go on and cannot read from the conversation: the goal, what is decided and why, the steps, the checks; or what you tried and where it failed." }
    struct SetModelGuideParams @schema { guide: String => "The guide: what work to give the model and what to keep from it, how to brief it, which options to start it with, and the sources it rests on." }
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
    enum SendDelivery @copy @snake { Steering, Starting, Joining, Queued, QueuedUnsupported, Scheduled }
    struct SendResult {
        #[serde(flatten)] result: BatchResult,
        ? delivery: SendDelivery,
        ? title: String,
        ? machine: String,
        ? message_id: String,
        ? due: u64,
    }
    struct SendResponse { results: Vec<SendResult> }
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

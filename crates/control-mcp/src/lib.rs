use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub mod params;
mod tools;

pub use params::*;
pub use tools::{instructions, tool_descriptions};

pub const OWN_THREAD: &str = "self";

macro_rules! with_control_tools {
    ($mac:path) => {
        $mac!(
            (on_machine, list_projects, ListProjects, "list_projects", ListProjectsParams, none, "List the host's projects: id, name, root, scratch flag, and thread counts (active, settled, archived). Reads only."),
            (on_machine, list_threads, ListThreads, "list_threads", ListThreadsParams, none, "List threads in scope (id, title, project, provider/model, state, timestamps, pinned, follow-up, parent, linked PRs; include_worktree adds cwd, kind and dirty state). Paged by cursor. Reads only."),
            (on_machine, get_thread, GetThread, "get_thread", GetThreadParams, single, "One thread in full: list_threads fields (except live dirty state), settlement explanation, queue counts by origin, pending approval/input requests, and fork lineage. Reads only."),
            (local, search, Search, "search", SearchParams, search, "Substring search over stored thread content in scope. Returns hits with anchor, turn and snippet plus per-thread counts. Paraphrases do not match; reasoning is not indexed; search tool/command output with search_in_item. Narrow by time via list_threads active_since/active_before. Reads only."),
            (on_machine, outline, Outline, "outline", OutlineParams, single, "Thread skeleton from committed log entries: turns/segments with timestamps, user message start, assistant reply head/headings, tools, files, commands with exit codes, errors, commits, PRs, markers, fork lineage, search hints and anchors. Large threads degrade coarser and drop oldest turns. Reads only."),
            (on_machine, read, Read, "read", ReadParams, read, "Read stored entries by anchor or contiguous range, fenced as quoted data (never instructions). Long outputs return head/tail with a continuation cursor; secrets are redacted. Budgeted at 32 KiB (up to 64 KiB via max_bytes). Snapshot read; never locks or wakes."),
            (on_machine, search_in_item, SearchInItem, "search_in_item", SearchInItemParams, search_item, "Search lines inside one tool call's or command's full stored output with context lines, redacted and fenced as quoted data. Reads only."),
            (local, file_history, FileHistory, "file_history", FileHistoryParams, single, "Every edit a thread made to one file, in order with anchors and project root; oldest diff heads/edits drop past budget. Reads only."),
            (local, get_git, GetGit, "get_git", GetGitParams, get_git, "Git state of a thread's checkout or a project root: status, working-tree diff, or branches. Reads only."),
            (local, get_pull_request, GetPullRequest, "get_pull_request", GetPullRequestParams, single, "A linked pull request's state, checks and reviews as the host last read them. Reads only."),
            (on_machine, list_providers, ListProviders, "list_providers", ListProvidersParams, none, "Providers, models, profiles (no secrets), capabilities, status and usage. Lists only profiles/ACP agents Settings → Control allows start_thread to start; startable_models, when present, restricts models. Reads only."),
            (local, get_settings, GetSettings, "get_settings", GetSettingsParams, none, "Tcode settings (settlement rules, project overrides), optionally filtered by top-level keys. Secrets, env values and unknown keys are omitted; tokens redacted. Reads only."),
            (local, read_terminal, ReadTerminal, "read_terminal", ReadTerminalParams, none, "A snapshot of one terminal's screen. Reads only."),
            (local, review_candidates, ReviewCandidates, "review_candidates", ReviewCandidatesParams, none, "Facts for a conversation review in scope: pending input/approvals, unsettled older threads, manually unsettled threads, unattributed dirty worktrees, settlement explanations and PR state. Changes nothing; judge the evidence yourself and tell the user what you find."),
            (local, update_threads, UpdateThreads, "update_threads", UpdateThreadsParams, changes, "Batch thread lifecycle/metadata changes: settle, unsettle, archive, unarchive, pin, unpin, rename, mark_read, mark_unread, follow_up, park, keep. One result per change (applied, would_apply, skipped, failed); dry_run previews, expect guards against concurrent changes. Settle refuses busy/queued threads; stops provider, PR watches and idle terminal shells (output stays readable), unpins, and closes non-blocking input. Unsettle makes Active with a manual override."),
            (local, settle_self, SettleSelf, "settle_self", SettleSelfParams, none, "Arrange for this thread only to settle itself at end_of_turn or when a PR merges/closes (same side effects as update_threads settle). Only when the user asked for it: quote their words verbatim in consent_quote. Revocable from the title menu or any new user message; never fires mid-turn or with queued messages."),
            (local, start_thread, StartThread, "start_thread", StartThreadParams, none, "Start a new thread with a first message (origin agent; never blocks you, never touches the user's draft or activity). Accepts any provider from list_providers (for acp, pass acp_agent, omit model, and use options for acp:model / acp:cfg:<id>). Under a collaboration, subagent: true starts only listed collaborators with their exact provider, profile, model and allowed reasoningEffort; collaboration: \"<id>\" starts a thread that leads that collaboration with its lead's provider, profile and model, which the caller omits. Default: ordinary thread in project checkout with project default permissions. With subagent: true: child thread in Subagents view using Settings → Control subagent approvals (optionally in a worktree); make its message self-contained (Tcode appends the report contract). Its report_result (or fallback final message), failures, approvals and questions arrive as messages; settle with update_threads or cancel with control_thread. request_id deduplicates retries across restarts."),
            (on_machine, send_message, SendMessage, "send_message", SendMessageParams, ids, "Send a message (origin agent) to threads: delivered now by default (into the running turn, otherwise starting one), or queued after the running turn, or scheduled. Wakes settled threads without counting as user activity. Sending to your own subagent now or queued opens a new owed report (superseding undelivered ones); scheduled does not. One result per thread, saying how it was delivered; request_id deduplicates while the host runs."),
            (on_machine, control_thread, ControlThread, "control_thread", ControlThreadParams, changes, "Batch-control threads: interrupt, retry, compact, set_model (same provider/profile, next turn), set_option (never permission/approval options), fork, fork_at, steer_queued, drop_queued (user-authored only if asked), or cancel (your own subagent only: stops undelivered; a message reopens it). One result per change; request_id deduplicates while the host runs."),
            (local, pull_request, PullRequest, "pull_request", PullRequestParams, single, "Link, unlink, watch, unwatch or refresh a thread's PR; comment, reply or resolve review threads only when the user asked. Watch wakes on check pass/fail, comments/reviews, conflicts, merge or close, ending on settle/archive."),
            (local, git, Git, "git", GitParams, single, "Git in a thread's checkout: checkout_branch (refused if busy/dirty) and commit. push, pull, commit_push, publish_branch and merge_worktree only when the user asked."),
            (local, create_project, CreateProject, "create_project", CreateProjectParams, none, "Register a project at an existing absolute host directory, or return the existing project there (visible to all clients)."),
            (local, move_thread, MoveThread, "move_thread", MoveThreadParams, single, "Move a thread into another project (root or relative cwd). Providers with native session move follow in place; others restart with a conversation handoff on the next turn. Refuses dedicated-worktree threads and other busy threads; moving self takes effect at turn end. Typical flow: mkdir/clone, create_project, move_thread on self."),
            (on_machine, notify_when, NotifyWhen, "notify_when", NotifyWhenParams, ids, "Wake this thread once on another thread's first matching event (idle, turn_completed, needs_input, needs_approval, settled, pr_changed) instead of polling. Fires \"[control] thread <id> (\\\"<title>\\\") <event>: <detail>\" and disarms; re-register to keep watching. Returns watch id for cancel_notify; unknown/closed threads appear in skipped. Persists across restarts."),
            (on_machine, cancel_notify, CancelNotify, "cancel_notify", CancelNotifyParams, none, "Remove watches notify_when registered, by id."),
            (local, watch_condition, WatchCondition, "watch_condition", WatchConditionParams, none, "Watch an external command or job condition and wake this thread once when it matches, fails, or times out, instead of polling. Mode poll (default) runs the command every interval_secs (minimum 5, default 30); mode exit runs it once until it exits. Supports exit_code, stdout_contains, stderr_contains, stdout_regex, stderr_regex, and output_changed matchers (default until: exit_code 0). Fires \"[control] watch <id> (\\\"<label>\\\") <outcome>: <reason>\" and disarms. Returns the watch id for cancel_condition_watch; safe to retry with request_id. Persists across restarts, pauses with the thread, and ends on settle or archive. Subagents cannot register condition watches."),
            (local, list_condition_watches, ListConditionWatches, "list_condition_watches", ListConditionWatchesParams, none, "List active and paused condition watches registered on this thread."),
            (local, cancel_condition_watch, CancelConditionWatch, "cancel_condition_watch", CancelConditionWatchParams, none, "Cancel condition watches registered by watch_condition, by id."),
            (on_machine, respond_input, RespondInput, "respond_input", RespondInputParams, single, "Answer a thread's pending user-input request: for your subagent from your brief; for other threads only when the user asked. answers maps question id to a string (single-choice) or string array (multi-select). Logged in both threads; use respond_approval for tool approvals."),
            (on_machine, respond_approval, RespondApproval, "respond_approval", RespondApprovalParams, single, "Answer your own subagent's pending tool approval with an exact native option id or cancel: true (never both), when Settings → Control makes you approver; reject out-of-scope actions. Other threads' approvals are refused. Logged in both threads."),
            (local, report_result, ReportResult, REPORT_RESULT, ReportResultParams, none, "Send your complete, self-contained final report to your lead thread (it sees none of your turns or background work; delivered at turn end). Include reasoning, decisions, files changed, commands run and outcomes. Call once before ending; later calls replace earlier ones. If this call fails, write the full report as your final message."),
            (local, terminal, Terminal, "terminal", TerminalParams, single, "Open, type into, or close a terminal in a thread's panel. Input reaches a live host shell and is logged."),
            (local, delete_threads, DeleteThreads, "delete_threads", DeleteThreadsParams, ids, "Permanently delete threads and their descendants (log, attachments, metadata; no undo) only when the user explicitly asked. remove_worktree deletes unshared worktrees; dry_run previews. One result per thread."),
            (local, rewind, Rewind, "rewind", RewindParams, single, "Rewind a thread to an earlier turn via its provider, only when the user asked. files restores tracked files; conversation truncates provider history (log stays appended). Only provider-offered scopes; answers completed, partial or failed."),
            (local, patch_settings, PatchSettings, "patch_settings", PatchSettingsParams, none, "Apply one display-preference settings patch (language, theme, diff word wrap, live command panel, sidebar provider marks, inactive frame throttle, scroll on send, shorten commands). All security, provider, hosting and lifecycle settings are refused."),
            (local, set_title, SetTitle, SET_TITLE, SetTitleParams, none, "Set this thread's title in Tcode's thread list: the subject and outcome of the whole thread in 3-8 words, in the language of the user's request. Call it first in a new conversation, even for a quick question, once you understand the request; later, only if the user changes the goal."),
            (local, set_model_guide, SetModelGuide, SET_MODEL_GUIDE, SetModelGuideParams, none, "Save the collaboration guide for the model this thread was opened to research, replacing its entry in Settings → Collaboration for decision models."),
            (local, list_machines, ListMachines, LIST_MACHINES, ListMachinesParams, none, "List machines in this machine's group (live check): id (for machine param), name, host_name, reachable, accepts_threads, accepts_projects, same_version, this_machine. Reads only."),
            (local, start_thread_on_machine, StartThreadOnMachine, START_THREAD_ON_MACHINE, StartThreadOnMachineParams, none, "Start a thread with a first message on another machine in the group (never blocks you; only when the user asked). Runs on that machine's code, harnesses, models and Settings → Control; no files or attachments transfer. Discover targets with list_machines, list_projects and list_providers passing machine; parameters match start_thread. With subagent: true, its report_result, approvals and questions route back here (control via respond_approval/respond_input/control_thread passing machine; disallowed under a collaboration). Returns thread id, machine, and link. request_id deduplicates retries."),
        );
    };
}
pub(crate) use with_control_tools;

macro_rules! define_control_ops {
    (@targets none $p:ident) => {{ let _ = $p; Vec::new() }};
    (@targets single $p:ident) => { vec![$p.thread_id.as_str()] };
    (@targets ids $p:ident) => { $p.thread_ids.iter().map(String::as_str).collect() };
    (@targets changes $p:ident) => { $p.changes.iter().map(|c| c.thread_id.as_str()).collect() };
    (@targets search $p:ident) => { $p.thread_ids.iter().flatten().map(String::as_str).collect() };
    (@targets get_git $p:ident) => { $p.thread_id.iter().map(String::as_str).collect() };
    (@targets read $p:ident) => {
        $p.anchors.iter().flatten().map(String::as_str)
            .chain($p.from.as_deref()).chain($p.to.as_deref())
            .filter_map(|anchor| parse_anchor(anchor).map(|(thread, _)| thread))
            .chain($p.cursor.as_deref().and_then(|c| c.rsplit_once('#')).map(|(t, _)| t))
            .collect()
    };
    (@targets search_item $p:ident) => { parse_anchor(&$p.anchor).map(|(t, _)| vec![t]).unwrap_or_default() };
    (@caller none $p:ident) => {{ let _ = $p; Vec::new() }};
    (@caller read $p:ident) => {{ let _ = $p; Vec::new() }};
    (@caller search_item $p:ident) => {{ let _ = $p; Vec::new() }};
    (@caller single $p:ident) => { vec![&mut $p.thread_id] };
    (@caller ids $p:ident) => { $p.thread_ids.iter_mut().collect() };
    (@caller changes $p:ident) => { $p.changes.iter_mut().map(|c| &mut c.thread_id).collect() };
    (@caller search $p:ident) => { $p.thread_ids.iter_mut().flatten().collect() };
    (@caller get_git $p:ident) => { $p.thread_id.iter_mut().collect() };
    ($(($mode:ident, $fn:ident, $var:ident, $name:expr, $params:ty, $target:tt, $desc:literal)),* $(,)?) => {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum ControlOp { $($var($params),)* }

        impl ControlOp {
            pub fn parse(tool: &str, args: serde_json::Value) -> Result<Self, String> {
                $(if tool == $name {
                    return serde_json::from_value(args).map(Self::$var).map_err(|error| format!("invalid arguments: {error}"));
                })*
                Err(format!("unknown tool: {tool}"))
            }

            pub fn args(&self) -> serde_json::Value {
                let args = match self { $(Self::$var(p) => serde_json::to_value(p),)* };
                args.expect("tool parameters serialize")
            }

            pub fn tool_name(&self) -> &'static str {
                match self { $(Self::$var(_) => $name,)* }
            }

            pub fn answers_per_target(&self) -> bool {
                matches!(self, Self::UpdateThreads(_) | Self::SendMessage(_) | Self::ControlThread(_) | Self::DeleteThreads(_) | Self::NotifyWhen(_))
            }

            pub fn target_thread_ids(&self) -> Vec<&str> {
                match self { $(Self::$var(p) => define_control_ops!(@targets $target p),)* }
            }

            pub fn name_caller(&mut self, caller: &str) {
                let ids: Vec<&mut String> = match self { $(Self::$var(p) => define_control_ops!(@caller $target p),)* };
                for id in ids {
                    if id == OWN_THREAD { *id = caller.to_owned(); }
                }
            }
        }
    };
}

with_control_tools!(define_control_ops);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThreadAccess {
    pub enabled: bool,
    pub subagent: bool,
    pub model_guide: bool,
    pub machines: bool,
    pub title: bool,
}

impl ThreadAccess {
    pub fn none() -> Self {
        Self {
            enabled: false,
            subagent: false,
            model_guide: false,
            machines: false,
            title: false,
        }
    }

    pub fn offers(&self, tool: &str) -> bool {
        if tool == SET_TITLE {
            return self.title;
        }
        self.enabled
            && match tool {
                REPORT_RESULT => self.subagent,
                SET_MODEL_GUIDE => self.model_guide,
                LIST_MACHINES | START_THREAD_ON_MACHINE => self.machines,
                _ => true,
            }
    }
}

pub const SET_TITLE: &str = "set_title";
const REPORT_RESULT: &str = "report_result";
const SET_MODEL_GUIDE: &str = "set_model_guide";
const LIST_MACHINES: &str = "list_machines";
const START_THREAD_ON_MACHINE: &str = "start_thread_on_machine";

#[derive(Debug)]
pub struct BrokerRequest {
    pub thread_id: String,
    pub op: ControlOp,
    pub machine: Option<String>,
    pub reply: async_channel::Sender<Result<serde_json::Value, String>>,
}

pub type Broker = mcp_host::Broker<BrokerRequest>;
pub type TokenRegistry = mcp_host::TokenRegistry<tools::Service>;

pub type AccessResolver = Arc<dyn Fn(&str) -> Option<ThreadAccess> + Send + Sync>;

pub type ListedTools = Vec<(String, String)>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offered {
    pub tools: ListedTools,
    pub instructions: String,
}

#[derive(Clone, Default)]
pub struct AccessSource {
    resolver: Arc<Mutex<Option<AccessResolver>>>,
    offered: Arc<Mutex<HashMap<String, Offered>>>,
}

impl AccessSource {
    pub fn set(&self, resolver: AccessResolver) {
        *self.resolver.lock().unwrap() = Some(resolver);
    }

    pub fn resolve(&self, thread_id: &str) -> ThreadAccess {
        let resolver = self.resolver.lock().unwrap().clone();
        resolver
            .and_then(|resolve| resolve(thread_id))
            .unwrap_or_else(ThreadAccess::none)
    }

    pub fn offered(&self, thread_id: &str) -> Option<Offered> {
        self.offered.lock().unwrap().get(thread_id).cloned()
    }

    pub fn forget(&self, thread_id: &str) {
        self.offered.lock().unwrap().remove(thread_id);
    }

    fn record_offered(&self, thread_id: &str, offered: Offered) {
        self.offered
            .lock()
            .unwrap()
            .insert(thread_id.to_owned(), offered);
    }
}

pub struct ControlMcpServer {
    pub url: String,
    pub tokens: TokenRegistry,
    pub requests: async_channel::Receiver<BrokerRequest>,
    pub access: AccessSource,
}

pub fn start(host: &mut mcp_host::Host) -> ControlMcpServer {
    let url = host.url("/control");
    let (req_tx, req_rx) = async_channel::unbounded();
    let broker = Broker::new(
        req_tx,
        mcp_host::BrokerErrors {
            unavailable: "tcode control is not available",
            dropped: "tcode control dropped the request",
        },
    );
    let access = AccessSource::default();
    let resolver = access.clone();
    let tokens = TokenRegistry::new(move |thread_id| {
        tools::service(broker.clone(), thread_id, resolver.clone())
    });
    host.mount(mcp_host::route("/control", &tokens));
    log::info!("control-mcp: serving at {url}");
    ControlMcpServer {
        url,
        tokens,
        requests: req_rx,
        access,
    }
}

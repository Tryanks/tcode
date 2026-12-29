//! Records of the `tcode_control` surface: what a thread's model did in Tcode
//! through it, and what its calls cover.

use std::collections::BTreeSet;

pub use agent::ControlAction;

crate::serde_types! {
    pub enum Reach @eq @snake {
        Every,
        Groups(Vec<String>),
    }

    /// Which projects a listing or a search covers. `Project` is the calling thread's own.
    pub enum ControlScope @eq @schema @snake {
        Project,
        Projects(Vec<String>),
        Host,
    }
}

impl Reach {
    pub fn limit(&self) -> Option<Vec<String>> {
        match self {
            Self::Every => None,
            Self::Groups(groups) => Some(groups.clone()),
        }
    }

    pub fn within(&self, shared: &[String]) -> Self {
        Self::Groups(match self {
            Self::Every => shared.to_vec(),
            Self::Groups(groups) => groups
                .iter()
                .filter(|group| shared.contains(group))
                .cloned()
                .collect(),
        })
    }
}

impl ControlScope {
    /// Whether it covers `target_project` for a caller in `caller_project`. A thread without
    /// a project is covered only by the whole host, or by `Project` for a caller that also
    /// has none.
    pub fn reaches(&self, caller_project: Option<&str>, target_project: Option<&str>) -> bool {
        match self {
            Self::Host => true,
            Self::Project => caller_project == target_project,
            Self::Projects(ids) => target_project.is_some_and(|id| ids.iter().any(|p| p == id)),
        }
    }
}

crate::serde_types! {
    /// The account profiles and models something may run: a space's members, or the threads
    /// `tcode_control` starts.
    pub enum AgentScope @default @eq @tag("type", "content") {
        /// Every enabled account profile and model, including ones added later.
        #[default]
        Every,
        /// Only these profiles; one added later is not among them.
        Only(Vec<AgentGrant>),
    }
}

impl AgentScope {
    pub fn is_every(&self) -> bool {
        *self == Self::Every
    }

    /// The grant for `profile_id`, when the scope holds that profile at all.
    pub fn agent(&self, profile_id: &str) -> Option<AgentAccess<'_>> {
        match self {
            Self::Every => Some(AgentAccess::Every),
            Self::Only(grants) => grants
                .iter()
                .find(|grant| grant.profile_id == profile_id)
                .map(AgentAccess::Granted),
        }
    }
}

crate::serde_types! {
    /// One account profile an [`AgentScope`] holds.
    pub struct AgentGrant @eq {
        profile_id: String,
        models: ModelGrant,
        /// For the ACP profile, the registry ids of the agents the scope holds.
        ? acp_agents: Vec<String>,
    }

    pub enum ModelGrant @eq @tag("type", "content") {
        /// Every model the profile offers, including ones it offers later.
        Every,
        Only(Vec<String>),
    }
}

/// What [`AgentScope::agent`] found for one profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentAccess<'a> {
    Every,
    Granted(&'a AgentGrant),
}

impl AgentAccess<'_> {
    pub fn allows_model(&self, model: Option<&str>) -> bool {
        match self {
            Self::Every => true,
            Self::Granted(grant) => match &grant.models {
                ModelGrant::Every => true,
                ModelGrant::Only(models) => {
                    model.is_some_and(|model| models.iter().any(|allowed| allowed == model))
                }
            },
        }
    }

    pub fn allows_acp_agent(&self, agent: Option<&str>) -> bool {
        match self {
            Self::Every => true,
            Self::Granted(grant) => {
                agent.is_some_and(|agent| grant.acp_agents.iter().any(|allowed| allowed == agent))
            }
        }
    }
}

crate::serde_types! {
    /// Whether a thread's model is given `tcode_control`, and which accounts and models the
    /// threads it starts may run. What it then does with it is the harness's to allow or ask
    /// about, as with any other tool.
    pub struct ControlSettings @eq {
        + enabled: bool,
        #[serde(default, skip_serializing_if = "AgentScope::is_every")]
        agents: AgentScope,
        ! machines: bool,
    }
}

impl Default for ControlSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            agents: AgentScope::Every,
            machines: true,
        }
    }
}

impl ControlSettings {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

crate::serde_types! {
    /// How far Tcode goes on its own with settlement.
    pub enum SettlementAutomation @copy @default @eq @snake {
        Off,
        Suggest,
        #[default]
        ExplicitSignals,
    }
}

impl SettlementAutomation {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

crate::serde_types! {
    pub struct FollowUp @eq {
        /// Unix seconds.
        since: u64,
        ? note: Option<String>,
    }

    pub enum SelfSettleWhen @eq @schema @snake {
        EndOfTurn,
        PrMerged { url: String },
        PrClosed { url: String },
    }

    /// The user's consent, quoted, for the thread to settle itself.
    pub struct SelfSettleGrant @eq {
        when: SelfSettleWhen,
        consent_quote: String,
        /// Unix seconds.
        granted_at: u64,
        ? turn_ended: bool,
    }

    pub struct FinishedWork @copy @eq {
        ? turn_ended: bool,
        ? suggested: bool,
    }

    /// The thread and idempotency key that started this thread through `start_thread`.
    pub struct StartedBy @eq {
        thread_id: String,
        request_id: String,
        /// The machine of the group `thread_id` is on, when it is not this one.
        ? machine: Option<String>,
    }

    /// The thread on another machine of the group that started this one as its subagent. This
    /// thread is an ordinary root thread here; only its report goes back.
    pub struct RemoteParent @eq {
        machine: String,
        thread_id: String,
        title: String,
    }

    /// A thread this thread started on another machine of the group: a reference and its last
    /// known state, never its content.
    pub struct RemoteChild @eq {
        machine: String,
        thread_id: String,
        title: String,
        request_id: String,
        /// Started as a subagent, which owes a report.
        subagent: bool,
        state: RemoteChildState,
        /// Unix seconds of the last change to `state`.
        updated_at: u64,
        /// What this machine still has to tell the other one.
        ? pending: Option<RemoteChildOp>,
        /// The id of the child's report the lead's harness took last, so the same report sent
        /// again is known as taken.
        ? report_taken: Option<String>,
        /// The other machine has not yet heard that `report_taken` was taken, and keeps the
        /// report until it does.
        ? report_taken_unsent: bool,
        ? turn: Option<TurnRef>,
        ? heard: Vec<String>,
        ? reach: Option<Reach>,
    }

    pub struct RemoteDispatch @eq {
        machine: String,
        request_id: String,
        title: String,
        sent_at: u64,
        ? reach: Option<Reach>,
    }

    pub struct TurnRef @eq {
        index: u64,
        ? started_at: Option<u64>,
    }

    pub struct Owed @eq {
        id: String,
        machine: String,
        to_thread: String,
        from_thread: String,
        item: OwedItem,
        ? reach: Option<Reach>,
    }

    pub enum OwedItem @eq @tag("type") {
        Asks {
            text: String,
            request: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            turn: Option<TurnRef>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            request_id: Option<String>,
        },
        State {
            state: RemoteChildState,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            turn: Option<TurnRef>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            request_id: Option<String>,
        },
        Moved { to: String },
        Op { op: OwedOp },
        Report {
            text: String,
            report: String,
            title: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            state: Option<RemoteChildState>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            turn: Option<TurnRef>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            request_id: Option<String>,
        },
        Watch { watch: String, title: String, text: String },
    }

    pub enum OwedOp @eq @tag("type") {
        Interrupt {
            #[serde(default, skip_serializing_if = "Option::is_none")]
            turn: Option<TurnRef>,
        },
        Cancel {
            #[serde(default, skip_serializing_if = "Option::is_none")]
            turn: Option<TurnRef>,
        },
        Settle {
            #[serde(default, skip_serializing_if = "Option::is_none")]
            turn: Option<TurnRef>,
        },
        Answer { approval: bool, args: serde_json::Value },
    }

    pub enum RemoteChildState @copy @eq @snake {
        Running,
        Reported,
        Failed,
        Cancelled,
        Interrupted,
        /// Its lead settled it.
        Settled,
        /// The machine left the group.
        MachineLeft,
    }

    pub enum RemoteChildOp @copy @eq @snake {
        Interrupt,
        Cancel,
        Settle,
    }

    /// A wake a thread on another machine of the group asked for on this thread's events, kept
    /// on this thread. It fires once, and its firing is kept until that machine has it.
    pub struct RemoteWatch @eq {
        id: String,
        machine: String,
        /// The watching thread, on `machine`.
        thread_id: String,
        events: BTreeSet<WatchEvent>,
        /// The message its firing sends, until `machine` has it.
        ? fired: Option<String>,
        ? group: Option<String>,
    }

    pub enum WatchEvent @copy @eq @ord @hash @schema @snake {
        Idle,
        TurnCompleted,
        NeedsInput,
        NeedsApproval,
        Settled,
        PrChanged,
    }

    /// A wake the caller asked for on other threads' events. Each thread in it wakes the caller
    /// once and then leaves it, so a watch nobody cancels cannot keep waking a thread for good.
    pub struct ControlWatch @eq {
        id: String,
        thread_ids: Vec<String>,
        events: BTreeSet<WatchEvent>,
        /// The space whose member's turn asked for it: what it wakes runs under
        /// that space's policy.
        ? space: Option<String>,
        ? reach: Option<Reach>,
        /// The machine of the group `thread_ids` are on, when it is not this one.
        ? machine: Option<String>,
    }
}

/// The semantic keys a [`ControlAction`] records, shared by the host that writes them and the
/// clients that put them in words. A [`ControlAction::detail`] is data only (a title, an id,
/// a name, a count, the user's or the model's own words), never a sentence.
pub mod action {
    pub const SETTLE: &str = "settle";
    /// The thread settled itself under the user's consent; detail: the consent quote.
    pub const SETTLED_ITSELF: &str = "settled_itself";
    pub const UNSETTLE: &str = "unsettle";
    pub const ARCHIVE: &str = "archive";
    pub const UNARCHIVE: &str = "unarchive";
    pub const PIN: &str = "pin";
    pub const UNPIN: &str = "unpin";
    /// Detail: the new title.
    pub const RENAME: &str = "rename";
    pub const MARK_READ: &str = "mark_read";
    pub const MARK_UNREAD: &str = "mark_unread";
    /// Detail: the note, if any.
    pub const FOLLOW_UP: &str = "follow_up";
    pub const FOLLOW_UP_OFF: &str = "follow_up_off";
    pub const PARK: &str = "park";
    pub const PARK_OFF: &str = "park_off";
    pub const KEEP: &str = "keep";
    pub const KEEP_OFF: &str = "keep_off";
    /// Detail: the consent quote.
    pub const SETTLE_SELF: &str = "settle_self";
    /// Detail: the watch id.
    pub const NOTIFY_WHEN: &str = "notify_when";
    /// Detail: the removed watch ids.
    pub const CANCEL_NOTIFY: &str = "cancel_notify";
    /// Detail: the request id.
    pub const RESPOND_INPUT: &str = "respond_input";
    /// Detail: the approval id.
    pub const RESPOND_APPROVAL: &str = "respond_approval";
    pub const TERMINAL_RUN: &str = "terminal_run";
    pub const TERMINAL_OPEN: &str = "terminal_open";
    /// Detail: the terminal id.
    pub const TERMINAL_INPUT: &str = "terminal_input";
    /// Detail: the terminal id.
    pub const TERMINAL_CLOSE: &str = "terminal_close";
    /// Detail: the deleted thread's title.
    pub const DELETE_THREADS: &str = "delete_threads";
    /// Detail: the turn id.
    pub const REWIND: &str = "rewind";
    /// Detail: the setting's key.
    pub const PATCH_SETTINGS: &str = "patch_settings";
    /// Detail: the model's id.
    pub const SET_MODEL_GUIDE: &str = "set_model_guide";
    pub const START_THREAD: &str = "start_thread";
    /// Detail: the target project's name and root.
    pub const MOVE: &str = "move";
    pub const SEND_QUEUED: &str = "send_queued";
    pub const SEND_STEERED: &str = "send_steered";
    pub const SEND_SCHEDULED: &str = "send_scheduled";
    pub const MESSAGE_DELIVERED: &str = "message_delivered";
    pub const MESSAGE_DROPPED: &str = "message_dropped";
    pub const INTERRUPT: &str = "interrupt";
    /// A subagent stopped by the thread that started it, its result undelivered.
    pub const CANCEL: &str = "cancel";
    /// Detail: the turn id.
    pub const RETRY: &str = "retry";
    pub const COMPACT: &str = "compact";
    /// Detail: the model id.
    pub const SET_MODEL: &str = "set_model";
    /// Detail: the option id.
    pub const SET_OPTION: &str = "set_option";
    pub const FORK: &str = "fork";
    /// Detail: the queued message id.
    pub const STEER_QUEUED: &str = "steer_queued";
    /// Detail: the queued message id.
    pub const DROP_QUEUED: &str = "drop_queued";
    /// The pull request operations; detail: the pull request.
    pub const PR_LINK: &str = "pr_link";
    pub const PR_UNLINK: &str = "pr_unlink";
    pub const PR_WATCH: &str = "pr_watch";
    pub const PR_UNWATCH: &str = "pr_unwatch";
    pub const PR_REFRESH: &str = "pr_refresh";
    pub const PR_COMMENT: &str = "pr_comment";
    pub const PR_REPLY: &str = "pr_reply";
    pub const PR_RESOLVE: &str = "pr_resolve";
    /// Detail: the branch.
    pub const GIT_CHECKOUT: &str = "git_checkout";
    pub const GIT_MERGE_WORKTREE: &str = "git_merge_worktree";
    pub const GIT_RELEASE_WORKTREE: &str = "git_release_worktree";
    pub const GIT_COMMIT: &str = "git_commit";
    pub const GIT_COMMIT_PUSH: &str = "git_commit_push";
    pub const GIT_PUSH: &str = "git_push";
    pub const GIT_PULL: &str = "git_pull";
    pub const GIT_PUBLISH_BRANCH: &str = "git_publish_branch";
    pub const GIT_INITIALIZE: &str = "git_initialize";
    /// Detail: the project root.
    pub const CREATE_PROJECT: &str = "create_project";

    pub fn is_receipt(action: &str) -> bool {
        matches!(action, MESSAGE_DELIVERED | MESSAGE_DROPPED)
    }
}

crate::serde_types! {
    /// One `tcode_control` write, as Settings → Control lists it.
    pub struct ControlActivityEntry @eq {
        target_thread_id: String,
        target_title: String,
        /// Unix milliseconds.
        at: u64,
        action: ControlAction,
    }
}

const RECORDED_BYTES: usize = 4096;

pub fn recorded(text: &str) -> (String, Option<u64>) {
    let kept = &text[..text.floor_char_boundary(RECORDED_BYTES)];
    let cut = text.len() - kept.len();
    (kept.to_owned(), (cut > 0).then_some(cut as u64))
}

pub fn typed(text: &str) -> String {
    let quoted = serde_json::Value::from(text).to_string();
    quoted[1..quoted.len() - 1].to_owned()
}

pub fn recorded_suffix(action: &ControlAction) -> String {
    let said = action.text.as_deref().or(action.command.as_deref());
    let text = said.map(|text| format!(" \"{}\"", typed(text)));
    let cut = action.cut.map(|bytes| format!(" (+{bytes} bytes)"));
    text.into_iter().chain(cut).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_keeps_whole_characters_within_4096_bytes_and_counts_the_rest() {
        let start = "a".repeat(4095);
        assert_eq!(recorded(&format!("{start}éb")), (start.clone(), Some(3)));
        assert_eq!(recorded(&format!("{start}b")), (format!("{start}b"), None));
    }
}

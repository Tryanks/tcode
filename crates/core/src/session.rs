use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent::{
    AgentEvent, ApprovalRequest, ChangeCompleteness, DeltaKind, FileChange, ItemContent,
    ItemStatus, PlanStep, ResumeCursor, RunPlace, ThreadItem, TokenUsage, ToolFamily, TurnStatus,
    UserInputDelivery, UserInputQuestion, WorkflowPhase,
};
use serde::{Deserialize, Serialize};

use crate::git::merge_file_changes_by_path;
use crate::project::{CutOff, CutOffCause};
use crate::relay::{one_line, truncate_chars};

mod boundaries;
mod queue;
mod streams;
mod superseded;

pub use boundaries::{RewindCut, TurnBoundaries, TurnBoundaryChange, TurnStarts};
pub use queue::{QueuedMessageKind, StoredQueuedMessage};
pub use streams::{ItemStreams, SupersededStream};
pub use superseded::{TurnSnapshots, drop_turn_diffs};

pub const TURN_INDEX_FOLD_VERSION: u32 = 10;

fn synthetic_entry_id(
    prefix: &str,
    ts: Option<u64>,
    next: &mut u64,
    mut exists: impl FnMut(&str) -> bool,
) -> String {
    let Some(ts) = ts else {
        *next += 1;
        return format!("{prefix}-{next}");
    };
    let base = format!("{prefix}-{ts}");
    let mut id = base.clone();
    let mut duplicate = 1;
    while exists(&id) {
        id = format!("{base}-{duplicate}");
        duplicate += 1;
    }
    id
}

pub const RESUME_PROMPT: &str = "Continue from where you left off.";

const STOPPED_MID_TURN: &str = "which stopped your last turn before it finished. Continue the task from where you left \
     off. Any command or tool call that was running may have partly run or not run at all: \
     check the current state before repeating it.";

pub fn models_lost_prompt() -> String {
    format!("The harness lost its model list and was restarted, {STOPPED_MID_TURN}")
}

pub fn cut_off_prompt(cut_off: &CutOff) -> String {
    let opening = match cut_off.cause {
        CutOffCause::Quit | CutOffCause::Restart => "Tcode was closed while you were working",
        CutOffCause::Unclean => "Tcode stopped unexpectedly while you were working",
    };
    let rest = if cut_off.background_only {
        "which stopped the work you had running in the background. Your last turn had already \
         finished. Check what that work completed, and run again only what you still need."
    } else {
        STOPPED_MID_TURN
    };
    format!("{opening}, {rest}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    pub file: String,
    pub line_start: u32,
    pub line_end: u32,
    pub side: ReviewSide,
    pub text: String,
    pub code_excerpt: String,
    pub(crate) section_id: String,
    pub(crate) section_title: String,
    pub(crate) start_index: usize,
    pub(crate) end_index: usize,
}

crate::serde_types! {
    pub enum ReviewSide @copy @eq @snake { Old, New }
}

impl ReviewComment {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        file: String,
        line_start: u32,
        line_end: u32,
        side: ReviewSide,
        text: String,
        code_excerpt: String,
        section_id: String,
        section_title: String,
        start_index: usize,
        end_index: usize,
    ) -> Self {
        Self {
            file,
            line_start: line_start.min(line_end),
            line_end: line_start.max(line_end),
            side,
            text,
            code_excerpt,
            section_id,
            section_title,
            start_index: start_index.min(end_index),
            end_index: start_index.max(end_index),
        }
    }

    pub fn range_label(&self) -> String {
        let marker = match self.side {
            ReviewSide::Old => "-",
            ReviewSide::New => "+",
        };
        if self.line_start == self.line_end {
            format!("{marker}{}", self.line_start)
        } else {
            format!("{marker}{} to {marker}{}", self.line_start, self.line_end)
        }
    }
}

fn escape_review_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn review_fence(contents: &str) -> String {
    let longest = contents
        .split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(3.max(longest + 1));
    format!("{fence}diff\n{}\n{fence}", contents.trim_end())
}

pub fn append_review_comments_to_prompt(prompt: &str, comments: &[ReviewComment]) -> String {
    if comments.is_empty() {
        return prompt.to_string();
    }
    let blocks = comments
        .iter()
        .map(|comment| {
            format!(
                "<review_comment sectionId=\"{}\" sectionTitle=\"{}\" filePath=\"{}\" startIndex=\"{}\" endIndex=\"{}\" rangeLabel=\"{}\">\n{}\n{}\n</review_comment>",
                escape_review_attribute(&comment.section_id),
                escape_review_attribute(&comment.section_title),
                escape_review_attribute(&comment.file),
                comment.start_index,
                comment.end_index,
                escape_review_attribute(&comment.range_label()),
                comment.text.trim(),
                review_fence(&comment.code_excerpt),
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let prompt = prompt.trim();
    if prompt.is_empty() {
        blocks
    } else {
        format!("{prompt}\n\n{blocks}")
    }
}

crate::serde_types! {
    pub struct Author @eq { device_id: String, name: String }
    pub struct StoredEvent { ? origin: Option<MessageOrigin>, ? author: Option<Author>, ? sender: Option<ThreadRef>, ? delivery: Option<MessageDelivery>, ts: Option<u64>, event: AgentEvent, ? elided: Option<u64> }
    pub enum MessageOrigin @copy @eq @snake { Human, Agent, Server }
    pub struct ThreadRef @eq { thread_id: String, title: String, ? machine: Option<String> }
    pub struct MessageDelivery @eq { how: DeliveryHow, ? sent_at: Option<u64>, ? due: Option<u64>, ? message_id: Option<String> }
}

pub use agent::DeliveryHow;

impl MessageOrigin {
    pub fn legacy(has_parent: bool) -> Self {
        if has_parent { Self::Agent } else { Self::Human }
    }
}

impl StoredEvent {
    pub fn user_entry_id(&self) -> Option<&str> {
        match &self.event {
            AgentEvent::ItemStarted(item)
            | AgentEvent::ItemUpdated(item)
            | AgentEvent::ItemCompleted(item)
                if matches!(item.content, ItemContent::UserMessage { .. }) =>
            {
                Some(&item.id)
            }
            AgentEvent::SteerRequested { request_id, .. } => Some(request_id),
            _ => None,
        }
    }

    pub fn unreadable(line: &str) -> Self {
        let line = line.trim_end_matches(['\n', '\r']);
        let ts = serde_json::from_str::<serde_json::Value>(line)
            .ok()
            .and_then(|row| row.get("ts")?.as_u64());
        StoredEvent {
            origin: None,
            author: None,
            sender: None,
            delivery: None,
            ts,
            event: AgentEvent::UnreadableRecord {
                line: line.to_owned(),
            },
            elided: None,
        }
    }

    pub fn item_id(&self) -> Option<&str> {
        match &self.event {
            AgentEvent::ItemStarted(item)
            | AgentEvent::ItemUpdated(item)
            | AgentEvent::ItemCompleted(item) => Some(&item.id),
            AgentEvent::Delta { item_id, .. } | AgentEvent::ItemBackgrounded { item_id, .. } => {
                Some(item_id)
            }
            AgentEvent::ProviderRelay {
                dual: Some(dual), ..
            } => Some(&dual.id),
            _ => None,
        }
    }

    pub fn withheld(&self, bytes: u64, row: Option<u64>) -> Self {
        StoredEvent {
            origin: self.origin,
            author: self.author.clone(),
            sender: self.sender.clone(),
            delivery: self.delivery.clone(),
            ts: self.ts,
            event: AgentEvent::RecordWithheld { bytes, row },
            elided: None,
        }
    }
}

impl From<AgentEvent> for StoredEvent {
    fn from(event: AgentEvent) -> Self {
        StoredEvent {
            origin: None,
            author: None,
            sender: None,
            delivery: None,
            ts: None,
            event,
            elided: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimelineEntry {
    pub id: String,
    pub content: EntryContent,
    pub ts: Option<u64>,
    pub finished_ts: Option<u64>,
    pub background: bool,
    pub turn: usize,
    pub agents: Vec<RunAgent>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunAgent {
    pub id: String,
    pub content: ItemContent,
    pub ts: Option<u64>,
    pub finished_ts: Option<u64>,
}

impl RunAgent {
    pub fn place(&self) -> Option<&RunPlace> {
        match &self.content {
            ItemContent::Subagent { in_run, .. } => in_run.as_ref(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunPhase<'a> {
    pub phase: Option<&'a WorkflowPhase>,
    pub agents: Vec<&'a RunAgent>,
}

impl TimelineEntry {
    pub fn run_phases(&self) -> Vec<RunPhase<'_>> {
        let EntryContent::Item(ItemContent::ToolCall {
            workflow: Some(workflow),
            ..
        }) = &self.content
        else {
            return Vec::new();
        };
        let mut phases = vec![RunPhase {
            phase: None,
            agents: Vec::new(),
        }];
        phases.extend(workflow.phases.iter().map(|phase| RunPhase {
            phase: Some(phase),
            agents: Vec::new(),
        }));
        for agent in &self.agents {
            let index = agent.place().and_then(|place| place.phase);
            let at = phases
                .iter()
                .position(|listed| index.is_some() && listed.phase.map(|p| p.index) == index)
                .unwrap_or(0);
            phases[at].agents.push(agent);
        }
        phases.retain(|listed| listed.phase.is_some() || !listed.agents.is_empty());
        phases
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TimelineSubagent<'a> {
    pub id: &'a str,
    pub run: Option<&'a str>,
    pub content: &'a ItemContent,
    pub background: bool,
    pub ts: Option<u64>,
    pub finished_ts: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnMeta {
    pub provider_turn_id: Option<String>,
    pub provider_checkpoint_id: Option<String>,
    pub steer_checkpoints: Vec<(String, String)>,
    pub start_ts: Option<u64>,
    pub end_ts: Option<u64>,
    pub status: Option<TurnStatus>,
    pub running: bool,
    pub changes: Option<TurnChangeSet>,
    pub timing: Option<TurnTiming>,
    pub served_model: Option<String>,
    pub cost_usd: Option<f64>,
    pub provider_duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TurnTiming {
    pub total_ms: u64,
    pub tool_ms: u64,
}

impl TurnTiming {
    pub fn new(total_ms: u64, tool_ms: u64) -> Self {
        Self { total_ms, tool_ms }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct ToolClock {
    open: HashSet<String>,
    union_start: Option<u64>,
    tool_ms: u64,
    clock: Option<u64>,
    turn_start: Option<u64>,
    untimed: bool,
}

impl ToolClock {
    fn begin_turn(&mut self, ts: u64) {
        self.advance(ts);
        self.turn_start = Some(ts);
        self.tool_ms = 0;
        if let Some(start) = self.union_start {
            self.union_start = Some(start.max(ts));
        }
    }

    fn observe(&mut self, ts: Option<u64>) {
        if let Some(ts) = ts {
            self.advance(ts);
        }
    }

    fn mark(&mut self, ts: Option<u64>, item_id: &str, active: bool) {
        let Some(ts) = ts else {
            self.untimed = true;
            return;
        };
        let ts = self.advance(ts);
        if active {
            if self.open.insert(item_id.to_owned()) && self.open.len() == 1 {
                self.union_start = Some(ts);
            }
        } else if self.open.remove(item_id) && self.open.is_empty() {
            self.close(ts);
        }
    }

    fn advance(&mut self, ts: u64) -> u64 {
        let clamped = self.clock.map_or(ts, |clock| ts.max(clock));
        self.clock = Some(clamped);
        clamped
    }

    fn close(&mut self, ts: u64) {
        if let Some(start) = self.union_start.take() {
            let start = self.turn_start.map_or(start, |bound| start.max(bound));
            self.tool_ms = self.tool_ms.saturating_add(ts.saturating_sub(start));
        }
    }

    fn finish(mut self, end: u64) -> u64 {
        self.close(end);
        self.tool_ms
    }
}

fn finish_timing(clock: ToolClock, end: Option<u64>) -> Option<TurnTiming> {
    let (start, end) = (clock.turn_start?, end?);
    if clock.untimed || end < start || clock.clock.is_some_and(|latest| end < latest) {
        return None;
    }
    Some(TurnTiming::new(end - start, clock.finish(end)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolLifecycle {
    Started,
    Updated,
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolState {
    Active,
    Finished,
    Unknown,
}

fn tool_item_state(content: &ItemContent) -> Option<ToolState> {
    let Some(status) = content.status() else {
        return matches!(
            content,
            ItemContent::ImageRead { .. }
                | ItemContent::WebSearch { .. }
                | ItemContent::Other { .. }
        )
        .then_some(ToolState::Unknown);
    };
    Some(match status {
        ItemStatus::InProgress => ToolState::Active,
        ItemStatus::Completed
        | ItemStatus::Failed
        | ItemStatus::Interrupted
        | ItemStatus::Declined => ToolState::Finished,
    })
}

fn tool_is_active(lifecycle: ToolLifecycle, state: ToolState) -> bool {
    match lifecycle {
        ToolLifecycle::Started => true,
        ToolLifecycle::Completed => false,
        ToolLifecycle::Updated => state != ToolState::Finished,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TurnChangeSet {
    pub changes: Vec<FileChange>,
    pub completeness: ChangeCompleteness,
}

pub fn worktree_summary(
    request: &agent::WorktreeRequest,
    answer: &agent::WorktreeAnswer,
) -> String {
    use agent::{WorktreeAnswer, WorktreeRequest};
    match (request, answer) {
        (WorktreeRequest::Create { name, .. }, WorktreeAnswer::Ready { path, reused }) => format!(
            "{} worktree `{name}` at `{}`",
            if *reused { "reused" } else { "created" },
            path.display()
        ),
        (WorktreeRequest::Create { name, .. }, WorktreeAnswer::Refused { error }) => {
            format!("could not create worktree `{name}`: {error}")
        }
        (WorktreeRequest::Remove { path }, WorktreeAnswer::Refused { error }) => {
            format!(
                "could not remove the worktree at `{}`: {error}",
                path.display()
            )
        }
        (WorktreeRequest::Create { name, .. }, WorktreeAnswer::Removed) => {
            format!("removed worktree `{name}`")
        }
        (WorktreeRequest::Remove { path }, _) => {
            format!("removed the worktree at `{}`", path.display())
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum EntryContent {
    Item(ItemContent),
    Steer {
        text: String,
        status: SteeringStatus,
        attachments: Vec<String>,
    },
    Feedback {
        text: String,
    },
    Error {
        message: String,
        limit_resets_at: Option<u64>,
    },
    #[rustfmt::skip]
    ProviderStartError { error: String },
    Warning {
        message: String,
    },
    RequestRetry {
        message: String,
    },
    ProviderRelay {
        from_provider: agent::ProviderKind,
        from_model: Option<String>,
        to_provider: agent::ProviderKind,
        to_model: Option<String>,
        prompt: Option<String>,
        moved_from: Option<std::path::PathBuf>,
        left: Option<agent::LeftSession>,
        dual: Option<Box<agent::DualRelay>>,
        first_request: Option<FirstRequest>,
    },
    ModelChanged {
        from: Option<String>,
        to: String,
        reason: Option<String>,
    },
    ContextCompacted(agent::Compaction),
    ContextWindowChanged {
        window: u64,
    },
    SettingsKept,
    SessionMoved {
        from: std::path::PathBuf,
        to: std::path::PathBuf,
    },
    ThreadMoved {
        from_machine_name: String,
    },
    Worktree {
        request: agent::WorktreeRequest,
        answer: agent::WorktreeAnswer,
    },
    ControlAction(agent::ControlAction),
    Rewound(Box<Rewound>),
    RewindFailed {
        checkpoint_id: String,
        mode: Option<agent::RewindMode>,
        failure: agent::RewindFailure,
    },
    Unreadable {
        line: String,
    },
    Withheld {
        bytes: u64,
        row: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rewound {
    pub checkpoint_id: String,
    pub mode: agent::RewindMode,
    pub later_history: agent::LaterHistory,
    pub removed: Vec<Arc<TimelineEntry>>,
    pub removed_turns: usize,
    pub files: Option<agent::RewindFiles>,
    pub incomplete: Option<agent::RewindIncomplete>,
    pub undo_token: Option<String>,
    pub branch: Option<String>,
    removed_meta: Vec<TurnMeta>,
    cut_steers: Option<(usize, Vec<(String, String)>)>,
}

impl Rewound {
    fn new(
        checkpoint_id: String,
        mode: agent::RewindMode,
        later_history: agent::LaterHistory,
    ) -> Self {
        Self {
            checkpoint_id,
            mode,
            later_history,
            removed: Vec::new(),
            removed_turns: 0,
            files: None,
            incomplete: None,
            undo_token: None,
            branch: None,
            removed_meta: Vec::new(),
            cut_steers: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirstRequest {
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastPrompt {
    pub tokens: u64,
    pub window: Option<u64>,
    pub at: Option<u64>,
}

fn relay_left_session(
    from: agent::ProviderKind,
    to: agent::ProviderKind,
    moved_from: &Option<std::path::PathBuf>,
    left: &Option<agent::LeftSession>,
    dual: bool,
) -> bool {
    !dual && (left.is_some() || moved_from.is_some() || from != to || !from.caps().relayed_history)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForkEdge {
    BeforePrompt { turn: usize, checkpoint_id: String },
    End,
    LeftEnd { turn: usize },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeftTurn<'a> {
    pub relay_turn: usize,
    pub provider: agent::ProviderKind,
    pub model: Option<&'a str>,
    pub session: Option<&'a agent::LeftSession>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RewindReturn<'a> {
    pub provider: agent::ProviderKind,
    pub model: Option<&'a str>,
    pub session: &'a agent::LeftSession,
    pub harness_rewinds: bool,
}

impl RewindReturn<'_> {
    pub const MODE: agent::RewindMode = agent::RewindMode::Conversation;
}

pub type UserContent<'a> = (&'a str, Option<SteeringStatus>, &'a [String]);

pub fn user_content(content: &EntryContent) -> Option<UserContent<'_>> {
    match content {
        EntryContent::Item(ItemContent::UserMessage { text, attachments }) => {
            Some((text, None, attachments))
        }
        EntryContent::Steer {
            text,
            status,
            attachments,
        } => Some((text, Some(*status), attachments)),
        EntryContent::Feedback { text } => Some((text, None, &[])),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SteeringStatus {
    Pending,
    Accepted,
}

crate::serde_types! {
    pub struct PendingUserInput { request_id: String, ? parent_item_id: Option<String>, questions: Vec<UserInputQuestion>, delivery: UserInputDelivery }
    pub enum LatestActivity @eq @tag("type", "content") {
        Thinking,
        Writing,
        Command { text: String },
        Edit { path: Option<String> },
        Read { path: String },
        WebSearch { query: String },
        Tool { name: String, target: Option<String> },
        Subagent { description: String },
        Other { kind: String, summary: Option<String> },
    }
}

impl LatestActivity {
    const MAX_CHARS: usize = 160;

    fn of(item: &ItemContent) -> Option<Self> {
        let clip = |text: &str| truncate_chars(&one_line(text), Self::MAX_CHARS);
        Some(match item {
            ItemContent::UserMessage { .. } => return None,
            ItemContent::Reasoning { .. } | ItemContent::PlanModeEntered { .. } => Self::Thinking,
            ItemContent::AssistantMessage { .. } | ItemContent::Plan { .. } => Self::Writing,
            ItemContent::CommandExecution { command, .. } => Self::Command {
                text: clip(command),
            },
            ItemContent::FileChange { changes, .. } => Self::Edit {
                path: changes.first().map(|change| clip(&change.path)),
            },
            ItemContent::ImageRead { path, .. } => Self::Read { path: clip(path) },
            ItemContent::WebSearch { query } => Self::WebSearch { query: clip(query) },
            ItemContent::ToolCall {
                name,
                input,
                family,
                workflow,
                ..
            } => match family.as_deref() {
                Some(ToolFamily::Read { path, .. }) => Self::Read { path: clip(path) },
                Some(ToolFamily::WebSearch { query, .. }) => Self::WebSearch { query: clip(query) },
                family => Self::Tool {
                    name: clip(name),
                    target: family
                        .and_then(ToolFamily::subject)
                        .or(workflow
                            .as_ref()
                            .map(|workflow| workflow.description.as_str()))
                        .map(str::to_owned)
                        .or_else(|| identifying_argument(input))
                        .map(|target| clip(&target)),
                },
            },
            ItemContent::Subagent { description, .. } => Self::Subagent {
                description: clip(description),
            },
            ItemContent::Other {
                provider_kind,
                summary,
            } => Self::Other {
                kind: clip(provider_kind),
                summary: other_argument(summary).map(|summary| clip(&summary)),
            },
        })
    }
}

fn item_is_in_progress(item: &ItemContent) -> bool {
    item.status() == Some(ItemStatus::InProgress)
}

pub fn other_argument(summary: &str) -> Option<String> {
    match serde_json::from_str::<serde_json::Value>(summary) {
        Ok(serde_json::Value::Object(mut map)) => {
            map.remove("type");
            map.remove("id");
            identifying_argument(&serde_json::Value::Object(map))
        }
        _ => Some(one_line(summary)).filter(|summary| !summary.is_empty()),
    }
}

pub fn identifying_argument(input: &serde_json::Value) -> Option<String> {
    use serde_json::Value;
    fn primitive(value: &Value) -> Option<String> {
        let text = match value {
            Value::String(text) => one_line(text),
            Value::Number(number) => number.to_string(),
            Value::Bool(_) | Value::Null | Value::Array(_) | Value::Object(_) => return None,
        };
        (!text.is_empty()).then_some(text)
    }
    match input {
        Value::Object(map) => map
            .values()
            .filter(|value| value.is_string())
            .find_map(primitive)
            .or_else(|| map.values().find_map(primitive)),
        Value::String(text) => Some(one_line(text)).filter(|text| !text.is_empty()),
        _ => None,
    }
}

crate::serde_types! {
    pub struct RunningTurn @copy @eq { turn: u64, started_at: Option<u64> }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timeline {
    pub entries: Vec<Arc<TimelineEntry>>,
    pub turns: Vec<TurnMeta>,
    pub turn_running: bool,
    pub turn_retry: Option<agent::TurnRetry>,
    pub pending_approvals: Vec<ApprovalRequest>,
    pub plan_steps: Vec<PlanStep>,
    pub plan_explanation: Option<String>,
    pub goal: Option<agent::Goal>,
    pub pending_user_input: Option<PendingUserInput>,
    pub child_request_answers: HashMap<(String, String), agent::ChildRequestAnswer>,
    pub usage: Option<TokenUsage>,
    pub resume: Option<ResumeCursor>,
    pub provider_session_id: Option<String>,
    pub model: Option<String>,
    last_served_model: Option<String>,
    pub last_turn_status: Option<TurnStatus>,
    pub rewind_unavailable: Option<agent::RewindFailureReason>,
    undo_open: bool,
    relays: usize,
    boundaries: TurnBoundaries,
    next_synthetic_id: u64,
    dual_holder: agent::DualRole,
    dual_pair: Option<String>,
    last_prompts: [Option<LastPrompt>; 2],
    awaiting_first_request: bool,
    committed_file_change_items: HashSet<String>,
    tool_clock: ToolClock,
    pub elided_outputs: HashMap<String, u64>,
    entry_index: EntryIndex,
}

#[derive(Debug, Clone, Default)]
struct EntryIndex {
    first: HashMap<String, usize>,
    last: HashMap<String, usize>,
    covered: usize,
}

impl PartialEq for EntryIndex {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Timeline {
    fn first_entry(&mut self, id: &str) -> Option<usize> {
        self.indexed_entry(id, |index| &index.first)
    }

    fn last_entry(&mut self, id: &str) -> Option<usize> {
        self.indexed_entry(id, |index| &index.last)
    }

    fn indexed_entry(
        &mut self,
        id: &str,
        map: fn(&EntryIndex) -> &HashMap<String, usize>,
    ) -> Option<usize> {
        let index = &mut self.entry_index;
        if index.covered > self.entries.len() {
            *index = EntryIndex::default();
        }
        for (position, entry) in self.entries.iter().enumerate().skip(index.covered) {
            index.first.entry(entry.id.clone()).or_insert(position);
            index.last.insert(entry.id.clone(), position);
        }
        index.covered = self.entries.len();
        let position = *map(index).get(id)?;
        if self.entries[position].id == id {
            return Some(position);
        }
        self.entry_index = EntryIndex::default();
        self.indexed_entry(id, map)
    }

    fn item_entry(&mut self, id: &str) -> Option<usize> {
        let position = self.last_entry(id)?;
        let entry = &self.entries[position];
        let ended_earlier = entry.finished_ts.is_some()
            && !entry.background
            && self
                .boundaries
                .current()
                .is_some_and(|turn| entry.turn < turn);
        (!ended_earlier).then_some(position)
    }

    fn reindex_entries(&mut self) {
        self.entry_index = EntryIndex::default();
        self.relays = self
            .entries
            .iter()
            .filter(|entry| match &entry.content {
                EntryContent::ProviderRelay {
                    from_provider,
                    to_provider,
                    moved_from,
                    left,
                    dual,
                    ..
                } => relay_left_session(
                    *from_provider,
                    *to_provider,
                    moved_from,
                    left,
                    dual.is_some(),
                ),
                _ => false,
            })
            .count();
    }

    pub fn fold_events(events: impl IntoIterator<Item = impl Into<StoredEvent>>) -> Self {
        let mut timeline = Self::default();
        for event in events {
            timeline.apply_stored(&event.into());
        }
        timeline
    }

    pub fn fold_stored<'a>(records: impl IntoIterator<Item = &'a StoredEvent>) -> Self {
        let mut timeline = Self::default();
        for record in records {
            timeline.apply_stored(record);
        }
        timeline
    }

    pub fn apply_stored(&mut self, stored: &StoredEvent) -> TurnBoundaryChange {
        if let Some(bytes) = stored.elided
            && let Some(item_id) = stored.item_id()
        {
            self.elided_outputs.insert(item_id.to_owned(), bytes);
        }
        self.apply_at(stored.ts, &stored.event)
    }

    pub fn latest_activity(&self) -> Option<LatestActivity> {
        if !self.turn_running {
            return None;
        }
        let turn = self.boundaries.current()?;
        let mut latest = None;
        for entry in self
            .entries
            .iter()
            .rev()
            .take_while(|entry| entry.turn == turn)
        {
            let EntryContent::Item(item) = &entry.content else {
                continue;
            };
            let Some(activity) = LatestActivity::of(item) else {
                continue;
            };
            if latest.is_none() {
                if matches!(activity, LatestActivity::Thinking) {
                    return Some(activity);
                }
                latest = Some(activity.clone());
            }
            if !entry.background && item_is_in_progress(item) {
                return Some(activity);
            }
        }
        latest
    }

    pub fn last_report(&self) -> Option<(&str, &str)> {
        self.entries
            .iter()
            .rev()
            .find_map(|entry| match &entry.content {
                EntryContent::Item(ItemContent::ToolCall {
                    name,
                    input,
                    status,
                    ..
                }) if is_report_result_tool(name) && *status != ItemStatus::InProgress => input
                    .get("text")
                    .and_then(serde_json::Value::as_str)
                    .map(|text| (entry.id.as_str(), text)),
                _ => None,
            })
    }

    pub fn mark_idle(&mut self) {
        self.turn_retry = None;
        self.boundaries.settle_running(None);
        self.clear_running_state();
        for turn in &mut self.turns {
            turn.running = false;
        }
    }

    fn clear_running_state(&mut self) {
        self.turn_running = false;
        self.pending_approvals.clear();
        self.pending_user_input = None;
    }

    pub fn running_items(&self) -> impl Iterator<Item = (&TimelineEntry, &ItemContent)> {
        self.entries
            .iter()
            .filter_map(|entry| match &entry.content {
                EntryContent::Item(content) if content.status() == Some(ItemStatus::InProgress) => {
                    Some((&**entry, content))
                }
                _ => None,
            })
    }

    pub fn running_background_items(&self) -> impl Iterator<Item = (&TimelineEntry, &ItemContent)> {
        self.running_items().filter(|(entry, _)| entry.background)
    }

    pub fn last_turn_runs_a_command(&self) -> bool {
        let last = self.turns.len().saturating_sub(1);
        self.running_items().any(|(entry, content)| {
            entry.turn == last
                && !entry.background
                && matches!(content, ItemContent::CommandExecution { .. })
        })
    }

    pub fn subagents(&self) -> impl DoubleEndedIterator<Item = TimelineSubagent<'_>> {
        self.entries.iter().flat_map(|entry| {
            let own = match &entry.content {
                EntryContent::Item(content @ ItemContent::Subagent { .. }) => {
                    Some(TimelineSubagent {
                        id: &entry.id,
                        run: None,
                        content,
                        background: entry.background,
                        ts: entry.ts,
                        finished_ts: entry.finished_ts,
                    })
                }
                _ => None,
            };
            own.into_iter()
                .chain(entry.agents.iter().map(|agent| TimelineSubagent {
                    id: &agent.id,
                    run: Some(&entry.id),
                    content: &agent.content,
                    background: entry.background,
                    ts: agent.ts,
                    finished_ts: agent.finished_ts,
                }))
        })
    }

    pub fn interrupted_process_work(&self) -> Vec<ThreadItem> {
        let interrupted = |id: &str, run: Option<&str>, content: &ItemContent| {
            let mut content = content.clone();
            content.set_status(ItemStatus::Interrupted);
            ThreadItem::child(id, run.map(str::to_owned), content)
        };
        let calls = self
            .running_items()
            .filter(|(entry, content)| match content {
                ItemContent::Subagent { .. } => false,
                ItemContent::ToolCall {
                    workflow: Some(_), ..
                } => true,
                _ => entry.background,
            });
        self.subagents()
            .filter(|subagent| item_is_in_progress(subagent.content))
            .map(|subagent| interrupted(subagent.id, subagent.run, subagent.content))
            .chain(calls.map(|(entry, content)| interrupted(&entry.id, None, content)))
            .collect()
    }

    fn measure_first_request(&mut self, measured: FirstRequest) {
        let relay = self.entries.iter_mut().rev().find(|entry| {
            matches!(
                &entry.content,
                EntryContent::ProviderRelay { dual: Some(_), .. }
            )
        });
        if let Some(entry) = relay
            && let EntryContent::ProviderRelay { first_request, .. } =
                &mut Arc::make_mut(entry).content
        {
            *first_request = Some(measured);
        }
    }

    fn settle_dual_holder(&mut self) {
        self.dual_holder = self
            .entries
            .iter()
            .rev()
            .find_map(|entry| match &entry.content {
                EntryContent::ProviderRelay {
                    dual: Some(dual), ..
                } => Some(dual.to),
                _ => None,
            })
            .unwrap_or_default();
    }

    pub fn last_prompt(&self, role: agent::DualRole) -> Option<LastPrompt> {
        self.last_prompts[role as usize]
    }

    fn dual_relays(&self) -> impl DoubleEndedIterator<Item = (usize, &agent::DualRelay)> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| match &entry.content {
                EntryContent::ProviderRelay {
                    dual: Some(dual), ..
                } => Some((index, dual.as_ref())),
                _ => None,
            })
    }

    pub fn hand_overs(&self) -> impl DoubleEndedIterator<Item = (usize, &agent::DualRelay)> {
        self.dual_relays()
            .map(|(index, dual)| (self.entries[index].turn, dual))
    }

    pub fn dual_role_at(&self, pair: &str, turn: usize) -> agent::DualRole {
        self.hand_overs()
            .rev()
            .find(|(opened, dual)| dual.pair == pair && *opened <= turn)
            .map_or(agent::DualRole::Lead, |(_, dual)| dual.to)
    }

    pub fn last_message(&self, turn: usize, pair: Option<&str>) -> Option<&str> {
        let end = self
            .left_session(turn)
            .map_or(self.turns.len(), |left| left.relay_turn);
        let same_session = |at: usize| {
            pair.is_none_or(|pair| self.dual_role_at(pair, at) == self.dual_role_at(pair, turn))
        };
        (0..end)
            .rev()
            .filter(|at| same_session(*at))
            .find_map(|at| {
                let turn = self.turns.get(at)?;
                turn.steer_checkpoints
                    .last()
                    .map(|(_, checkpoint)| checkpoint)
                    .or(turn.provider_checkpoint_id.as_ref())
            })
            .map(String::as_str)
    }

    pub fn missed_from(&self, pair: &str, role: agent::DualRole) -> Option<usize> {
        let mut missed = None;
        for (index, dual) in self.dual_relays().filter(|(_, dual)| dual.pair == pair) {
            if dual.to == role {
                missed = None;
            } else {
                missed.get_or_insert(index);
            }
        }
        missed
    }

    pub fn has_relays(&self) -> bool {
        self.relays > 0
    }

    fn relay(&self, found: impl Fn(usize) -> bool) -> Option<LeftTurn<'_>> {
        if self.relays == 0 {
            return None;
        }
        self.entries.iter().find_map(|entry| match &entry.content {
            EntryContent::ProviderRelay {
                from_provider,
                from_model,
                to_provider,
                moved_from,
                left,
                dual,
                ..
            } if found(entry.turn)
                && relay_left_session(
                    *from_provider,
                    *to_provider,
                    moved_from,
                    left,
                    dual.is_some(),
                ) =>
            {
                Some(LeftTurn {
                    relay_turn: entry.turn,
                    provider: *from_provider,
                    model: from_model.as_deref(),
                    session: left.as_ref(),
                })
            }
            _ => None,
        })
    }

    pub fn left_session(&self, turn: usize) -> Option<LeftTurn<'_>> {
        self.relay(|relay_turn| relay_turn > turn)
    }

    pub fn rewind_return(&self, turn: usize, absolute: usize) -> Option<Option<RewindReturn<'_>>> {
        let (left, harness_rewinds) = match self.relay(|relay_turn| relay_turn == turn) {
            Some(left) => (left, false),
            None => (self.left_session(turn)?, true),
        };
        Some(left.session.and_then(|session| {
            let offered = !harness_rewinds
                || left
                    .provider
                    .caps()
                    .rewind
                    .is_some_and(|control| control.offers(RewindReturn::MODE, absolute, false));
            offered.then_some(RewindReturn {
                provider: left.provider,
                model: left.model,
                session,
                harness_rewinds,
            })
        }))
    }

    pub fn fork_edge(&self, turn: usize) -> Option<ForkEdge> {
        self.turns
            .get(turn)
            .filter(|meta| !meta.running && meta.status.is_some())?;
        let next = turn + 1;
        if let Some(left) = self.left_session(turn) {
            left.session?;
            left.provider.caps().fork_at.then_some(())?;
            if left.relay_turn == next {
                return Some(ForkEdge::LeftEnd { turn: next });
            }
            return Some(ForkEdge::BeforePrompt {
                turn: next,
                checkpoint_id: self.turns.get(next)?.provider_checkpoint_id.clone()?,
            });
        }
        let Some(meta) = self.turns.get(next) else {
            return Some(ForkEdge::End);
        };
        if let Some(checkpoint_id) = &meta.provider_checkpoint_id {
            return Some(ForkEdge::BeforePrompt {
                turn: next,
                checkpoint_id: checkpoint_id.clone(),
            });
        }
        let holds_more = self.turns.len() > next + 1
            || self
                .entries
                .iter()
                .filter(|entry| entry.turn == next)
                .any(|entry| match &entry.content {
                    EntryContent::Rewound(rewound) => {
                        rewound.later_history == agent::LaterHistory::HiddenUntilNextSend
                    }
                    EntryContent::Item(ItemContent::UserMessage { .. })
                    | EntryContent::Steer { .. } => true,
                    _ => false,
                });
        (!holds_more).then_some(ForkEdge::End)
    }

    pub fn running_turn(&self) -> Option<RunningTurn> {
        let turn = self.turns.len().checked_sub(1)?;
        (self.turn_running && self.turns[turn].running).then(|| RunningTurn {
            turn: turn as u64,
            started_at: self.turns[turn].start_ts,
        })
    }

    pub fn settle_running_turn(
        &mut self,
        turn_running: bool,
        running: Option<usize>,
        started_at: Option<u64>,
    ) {
        let running = running.filter(|turn| turn_running && *turn < self.turns.len());
        self.turn_running = turn_running;
        self.boundaries.settle_running(running);
        for (index, turn) in self.turns.iter_mut().enumerate() {
            turn.running = running == Some(index);
        }
        if let (Some(turn), Some(started_at)) = (running, started_at) {
            self.turns[turn].start_ts = Some(started_at);
        }
    }

    pub fn first_user_message(&self) -> Option<&str> {
        self.entries.iter().find_map(|entry| match &entry.content {
            EntryContent::Item(ItemContent::UserMessage { text, .. })
            | EntryContent::Steer { text, .. } => Some(text.as_str()),
            _ => None,
        })
    }

    pub fn apply_at(&mut self, ts: Option<u64>, event: &AgentEvent) -> TurnBoundaryChange {
        if self.turn_is_open() && !matches!(event, AgentEvent::TurnCompleted { .. }) {
            self.tool_clock.observe(ts);
        }
        let boundary = self.boundaries.apply(event);
        if boundary.opened && boundary.rewind.is_none() {
            self.push_turn(ts);
        }
        self.apply_payload(ts, event, &boundary);
        boundary
    }

    fn apply_payload(
        &mut self,
        ts: Option<u64>,
        event: &AgentEvent,
        boundary: &TurnBoundaryChange,
    ) {
        macro_rules! match_payload {
            ([ $($pat:pat => ($prefix:literal, $content:expr)),* $(,)? ] $($rest:tt)*) => {
                match event {
                    $($pat => self.push_synthetic($prefix, ts, $content),)*
                    $($rest)*
                }
            };
        }
        match_payload!(
            [
                AgentEvent::Warning { message } => ("warning", EntryContent::Warning { message: message.clone() }),
                AgentEvent::ProviderStartFailed { error } => ("error", EntryContent::ProviderStartError { error: error.clone() }),
                AgentEvent::Error { message, .. } => ("error", EntryContent::Error { message: message.clone(), limit_resets_at: None }),
                AgentEvent::ControlAction(action) => ("control", EntryContent::ControlAction(action.clone())),
                AgentEvent::ContextWindowChanged { window } => ("context-window", EntryContent::ContextWindowChanged { window: *window }),
                AgentEvent::SettingsKept => ("settings-kept", EntryContent::SettingsKept),
                AgentEvent::SessionMoved { from, to, .. } => ("moved", EntryContent::SessionMoved { from: from.clone(), to: to.clone() }),
                AgentEvent::ThreadMoved { from_machine_name } => ("thread-moved", EntryContent::ThreadMoved { from_machine_name: from_machine_name.clone() }),
                AgentEvent::WorktreeResolved { request, answer, .. } => ("worktree", EntryContent::Worktree { request: request.clone(), answer: answer.clone() }),
                AgentEvent::UnreadableRecord { line } => ("unreadable", EntryContent::Unreadable { line: line.clone() }),
                AgentEvent::RecordWithheld { bytes, row } => ("withheld", EntryContent::Withheld { bytes: *bytes, row: *row }),
            ]
            AgentEvent::TurnRetry { retry } => {
                self.turn_retry = retry.clone();
            }
            AgentEvent::ProviderRelay {
                from_provider,
                from_model,
                to_provider,
                to_model,
                prompt,
                moved_from,
                left,
                dual,
            } => {
                let turn = self.begin_user_turn();
                if relay_left_session(*from_provider, *to_provider, moved_from, left, dual.is_some()) {
                    self.relays += 1;
                }
                let id = match dual {
                    Some(dual) => dual.id.clone(),
                    None => self.synthetic_id("relay", ts),
                };
                self.push_entry(
                    id,
                    turn,
                    ts,
                    EntryContent::ProviderRelay {
                        from_provider: *from_provider,
                        from_model: from_model.clone(),
                        to_provider: *to_provider,
                        to_model: to_model.clone(),
                        prompt: prompt.clone(),
                        moved_from: moved_from.clone(),
                        left: left.clone(),
                        dual: dual.clone().map(Box::new),
                        first_request: None,
                    },
                );
                if let Some(dual) = dual {
                    if self.dual_pair.as_ref() != Some(&dual.pair) {
                        self.dual_pair = Some(dual.pair.clone());
                        let last = self.last_prompts[self.dual_holder as usize];
                        self.last_prompts = [None; 2];
                        self.last_prompts[dual.from as usize] = last;
                    }
                    self.dual_holder = dual.to;
                    self.last_served_model.clone_from(to_model);
                    self.awaiting_first_request = true;
                }
            }
            AgentEvent::SessionStarted {
                provider_session_id,
                resume,
                model,
            } => {
                self.provider_session_id = Some(provider_session_id.clone());
                self.resume = Some(resume.clone());
                if model.is_some() {
                    self.model = model.clone();
                }
                self.last_served_model = self.model.clone();
            }
            AgentEvent::ServedModel {
                model,
                from,
                reason,
            } => {
                let turn = self.ensure_turn();
                self.turns[turn].served_model = Some(model.clone());
                let same_model = self
                    .last_served_model
                    .as_deref()
                    .map(agent::claude::strip_context_window_suffix)
                    == Some(agent::claude::strip_context_window_suffix(model));
                if !same_model {
                    self.push_synthetic_in_turn(
                        "model",
                        turn,
                        ts,
                        EntryContent::ModelChanged {
                            from: from.clone(),
                            to: model.clone(),
                            reason: reason.clone(),
                        },
                    );
                }
                self.last_served_model = Some(model.clone());
            }
            AgentEvent::TurnStarted { turn_id } => {
                self.turn_retry = None;
                if let Some(usage) = self.usage.as_mut()
                    && usage.freshness == agent::ContextFreshness::Current
                {
                    usage.freshness = agent::ContextFreshness::LastKnown;
                }
                let turn = self.ensure_turn();
                if let Some(ts) = ts {
                    self.turns[turn].start_ts = Some(ts);
                    self.tool_clock.begin_turn(ts);
                }
                self.turns[turn].provider_turn_id = Some(turn_id.clone());
                self.turns[turn].running = true;
                self.turn_running = true;
                self.last_turn_status = None;
            }
            AgentEvent::TurnAccepted { .. }
            | AgentEvent::ContinuationDeclined
            | AgentEvent::ModelsLost { .. }
            | AgentEvent::WorktreeRequested { .. }
            | AgentEvent::McpServersNotAttached
            | AgentEvent::BackgroundTasksChanged { .. }
            | AgentEvent::ScheduledWakes { .. }
            | AgentEvent::WokenOnSchedule { .. }
            | AgentEvent::SubagentProgressed { .. }
            | AgentEvent::SettingsApplied { .. }
            | AgentEvent::BackgroundTaskList { .. } => {}
            AgentEvent::TurnChangesUpdated {
                turn_id,
                changes,
                completeness,
            } => {
                let turn = boundary
                    .target
                    .expect("snapshot or checkpoint opens a turn");
                if !turn_id.is_empty() {
                    self.turns[turn].provider_turn_id = Some(turn_id.clone());
                }
                self.turns[turn].changes = Some(TurnChangeSet {
                    changes: changes.clone(),
                    completeness: *completeness,
                });
            }
            AgentEvent::TurnCheckpoint {
                turn_id,
                checkpoint_id,
            } => {
                let turn = boundary
                    .target
                    .expect("snapshot or checkpoint opens a turn");
                self.turns[turn].provider_turn_id = Some(turn_id.clone());
                self.turns[turn].provider_checkpoint_id = Some(checkpoint_id.clone());
            }
            AgentEvent::SteerCheckpoint {
                request_id,
                checkpoint_id,
            } => {
                if let Some(turn) = boundary.target.and_then(|turn| self.turns.get_mut(turn)) {
                    turn.steer_checkpoints
                        .push((request_id.clone(), checkpoint_id.clone()));
                }
            }
            AgentEvent::CheckpointsCleared => {
                for turn in &mut self.turns {
                    turn.provider_checkpoint_id = None;
                    turn.steer_checkpoints.clear();
                }
                self.close_undo();
                for entry in &mut self.entries {
                    if matches!(&entry.content, EntryContent::Rewound(rewound) if rewound.branch.is_some())
                        && let EntryContent::Rewound(rewound) = &mut Arc::make_mut(entry).content
                    {
                        rewound.branch = None;
                    }
                }
            }
            AgentEvent::RewindUndoClosed => self.close_undo(),
            AgentEvent::RewindAvailability { unavailable } => {
                self.rewind_unavailable = *unavailable;
            }
            AgentEvent::RewindCompleted {
                checkpoint_id,
                mode,
                later_history,
                files,
                incomplete,
                undo_token,
                ..
            } => {
                let mut rewound = Rewound {
                    files: files.clone(),
                    incomplete: incomplete.clone(),
                    branch: undo_token
                        .clone()
                        .filter(|_| *later_history == agent::LaterHistory::Branch),
                    ..Rewound::new(checkpoint_id.clone(), *mode, *later_history)
                };
                if let Some(cut) = &boundary.rewind {
                    self.close_undo();
                    self.rewind_conversation(cut, &mut rewound);
                    rewound.undo_token = undo_token.clone();
                    self.undo_open = undo_token.is_some();
                    self.push_turn(ts);
                } else if mode.includes_conversation() {
                    log::warn!(
                        "provider rewind target is absent from the local timeline: {checkpoint_id}"
                    );
                }
                self.push_rewound(ts, rewound);
            }
            AgentEvent::RelayUndone { relay } => {
                let mut rewound = Rewound::new(
                    relay.clone(),
                    RewindReturn::MODE,
                    agent::LaterHistory::Truncated,
                );
                if let Some(cut) = &boundary.rewind {
                    self.close_undo();
                    self.rewind_conversation(cut, &mut rewound);
                    self.push_turn(ts);
                }
                self.push_rewound(ts, rewound);
            }
            AgentEvent::RewindUndone { checkpoint_id } => {
                if boundary.undone {
                    self.undo_rewind(checkpoint_id);
                }
            }
            AgentEvent::RewindFailed {
                checkpoint_id,
                mode,
                failure,
            } => self.push_rewind_failure(ts, checkpoint_id, Some(*mode), failure),
            AgentEvent::RewindUndoFailed {
                checkpoint_id,
                failure,
            } => self.push_rewind_failure(ts, checkpoint_id, None, failure),
            AgentEvent::RewindPreviewed { .. } => {}
            AgentEvent::TurnCompleted { status, usage, .. } => {
                let newly_completed = self
                    .boundaries
                    .current()
                    .is_none_or(|turn| self.turns[turn].status.is_none());
                let usage = usage.map(|mut usage| {
                    usage.context_window = usage
                        .context_window
                        .or(self.usage.and_then(|u| u.context_window));
                    if let Some(processed) = usage.turn_processed_tokens {
                        let previous = self
                            .usage
                            .and_then(|u| u.total_processed_tokens)
                            .unwrap_or(0);
                        usage.total_processed_tokens =
                            Some(previous.saturating_add(if newly_completed {
                                processed
                            } else {
                                0
                            }));
                    }
                    usage
                });
                self.turn_running = false;
                self.last_turn_status = Some(*status);
                if let Some(turn) = self.boundaries.current() {
                    if ts.is_some() {
                        self.turns[turn].end_ts = ts;
                    }
                    self.turns[turn].status = Some(*status);
                    self.turns[turn].running = false;
                    if let Some(usage) = usage {
                        self.turns[turn].cost_usd = usage.cost_usd;
                        self.turns[turn].provider_duration_ms = usage.duration_ms;
                    }
                    let clock = std::mem::take(&mut self.tool_clock);
                    if let Some(timing) = finish_timing(clock, self.turns[turn].end_ts) {
                        self.turns[turn].timing = Some(timing);
                    }
                }
                if usage.is_some() {
                    self.usage = usage;
                }
            }
            AgentEvent::ItemStarted(item) => {
                self.upsert_item(ts, item, ToolLifecycle::Started);
                self.track_tool_item(ts, item, ToolLifecycle::Started);
            }
            AgentEvent::ItemUpdated(item) | AgentEvent::ItemCompleted(item)
                if self.run_launch_unheld(item) => {}
            AgentEvent::ItemUpdated(item) => {
                self.upsert_item(ts, item, ToolLifecycle::Updated);
                self.track_tool_item(ts, item, ToolLifecycle::Updated);
            }
            AgentEvent::ItemBackgrounded {
                item_id,
                parent_item_id,
            } => {
                if parent_item_id.is_none()
                    && let Some(position) = self.item_entry(item_id)
                {
                    Arc::make_mut(&mut self.entries[position]).background = true;
                    if self.turn_is_open() {
                        self.tool_clock.mark(ts, item_id, false);
                    }
                }
            }
            AgentEvent::ItemCompleted(item) => {
                let observed = self.item_entry(&item.id).is_some();
                self.upsert_item(ts, item, ToolLifecycle::Completed);
                if observed
                    && item.parent_item_id.is_none()
                    && let Some(position) = self.item_entry(&item.id)
                {
                    Arc::make_mut(&mut self.entries[position]).finished_ts = ts;
                }
                self.track_tool_item(ts, item, ToolLifecycle::Completed);
                if matches!(
                    &item.content,
                    ItemContent::FileChange {
                        status: ItemStatus::Completed,
                        ..
                    }
                ) {
                    self.committed_file_change_items.insert(item.id.clone());
                    if let Some(turn) = self.item_turn(&item.id) {
                        self.refresh_partial_turn_changes(turn);
                    }
                }
            }
            AgentEvent::SteerRequested {
                request_id,
                text,
                attachments,
            } => self.request_steer(ts, request_id, text, attachments),
            AgentEvent::SteerAccepted { request_id } => {
                self.accept_steer(request_id, boundary.target)
            }
            AgentEvent::SteerRejected { request_id } => self.reject_steer(request_id),
            AgentEvent::Delta {
                item_id,
                kind,
                text,
            } => self.apply_delta(ts, item_id, *kind, text),
            AgentEvent::ApprovalRequested(request) => {
                if !self.pending_approvals.iter().any(|r| r.id == request.id) {
                    self.pending_approvals.push(request.clone());
                }
            }
            AgentEvent::ApprovalResolved {
                request_id,
                decision,
            } => {
                self.pending_approvals.retain(|r| r.id != *request_id);
                if let agent::ApprovalDecision::Feedback(text) = decision {
                    self.push_synthetic(
                        "feedback",
                        ts,
                        EntryContent::Feedback { text: text.clone() },
                    );
                }
            }
            AgentEvent::UserInputRequested {
                request_id,
                parent_item_id,
                questions,
                delivery,
            } => {
                self.pending_user_input = Some(PendingUserInput {
                    request_id: request_id.clone(),
                    parent_item_id: parent_item_id.clone(),
                    questions: questions.clone(),
                    delivery: *delivery,
                });
            }
            AgentEvent::UserInputResolved { request_id, .. } => {
                if self
                    .pending_user_input
                    .as_ref()
                    .is_some_and(|pending| pending.request_id == *request_id)
                {
                    self.pending_user_input = None;
                }
            }
            AgentEvent::TokenUsage(usage) => {
                let mut usage = *usage;
                let reported_window = usage.context_window;
                usage.context_window =
                    reported_window.or(self.usage.and_then(|u| u.context_window));
                if usage.turn_processed_tokens.is_some() || usage.total_processed_tokens.is_none() {
                    usage.total_processed_tokens = self
                        .usage
                        .and_then(|u| u.total_processed_tokens)
                        .or(usage.total_processed_tokens);
                }
                self.usage = Some(usage);
                if self.turn_running
                    && usage.freshness == agent::ContextFreshness::Current
                    && let Some(tokens) = usage.prompt_tokens
                {
                    let last = &mut self.last_prompts[self.dual_holder as usize];
                    *last = Some(LastPrompt {
                        tokens,
                        window: reported_window.or(last.and_then(|last| last.window)),
                        at: ts,
                    });
                    if std::mem::take(&mut self.awaiting_first_request)
                        && let Some(cached_tokens) = usage.cached_input_tokens
                    {
                        self.measure_first_request(FirstRequest {
                            prompt_tokens: tokens,
                            cached_tokens,
                        });
                    }
                }
            }
            AgentEvent::RequestRetry { message } => {
                let content = EntryContent::RequestRetry {
                    message: message.clone(),
                };
                match self.entries.last_mut() {
                    Some(last) if matches!(last.content, EntryContent::RequestRetry { .. }) => {
                        *last = Arc::new(TimelineEntry {
                            content,
                            ..(**last).clone()
                        });
                    }
                    _ => self.push_synthetic("retry", ts, content),
                }
            }
            AgentEvent::UsageLimitReached { resets_at } => {
                let Some((index, entry)) = self
                    .entries
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, entry)| matches!(entry.content, EntryContent::Error { .. }))
                else {
                    return;
                };
                let EntryContent::Error { message, .. } = &entry.content else {
                    unreachable!();
                };
                self.entries[index] = Arc::new(TimelineEntry {
                    id: entry.id.clone(),
                    content: EntryContent::Error {
                        message: message.clone(),
                        limit_resets_at: Some(*resets_at),
                    },
                    ts: entry.ts,
                    finished_ts: None,
                    background: false,
                    turn: entry.turn,
                    agents: Vec::new(),
                });
            }
            AgentEvent::SessionClosed { reason } => {
                self.turn_retry = None;
                if let Some(reason) = reason {
                    self.push_synthetic(
                        "error",
                        ts,
                        EntryContent::Error {
                            message: reason.clone(),
                            limit_resets_at: None,
                        },
                    );
                }
                self.clear_running_state();
                if let Some(turn) = self.boundaries.current() {
                    self.turns[turn].running = false;
                }
            }
            AgentEvent::PlanUpdated {
                steps, explanation, ..
            } => {
                self.plan_steps = steps.clone();
                self.plan_explanation = explanation.clone();
            }
            AgentEvent::GoalUpdated { goal } => self.goal = goal.clone(),
            AgentEvent::ChildRequestSettled {
                child_id,
                request_id,
                answer,
            } => {
                self.child_request_answers
                    .insert((child_id.clone(), request_id.clone()), answer.clone());
            }
            AgentEvent::ContextCompacted(compaction) => {
                let in_progress = compaction.in_progress;
                let usage = self.usage.get_or_insert_with(Default::default);
                if in_progress && usage.freshness == agent::ContextFreshness::Compacting {
                    return;
                }
                usage.freshness = if in_progress {
                    agent::ContextFreshness::Compacting
                } else {
                    agent::ContextFreshness::AwaitingObservation
                };
                if !in_progress {
                    usage.used_tokens = None;
                    usage.input_tokens = None;
                    usage.cached_input_tokens = None;
                    usage.output_tokens = None;
                    usage.prompt_tokens = None;
                    self.last_prompts[self.dual_holder as usize] = None;
                }
                self.push_synthetic(
                    "compacted",
                    ts,
                    EntryContent::ContextCompacted(compaction.clone()),
                );
            }
            AgentEvent::PromptSuggested { .. }
            | AgentEvent::ProviderCommands { .. }
            | AgentEvent::ProviderModels { .. }
            | AgentEvent::ProviderOptions { .. }
            | AgentEvent::SessionModel { .. } => {}
        );
    }

    fn provider_turn(&self, turn_id: &str) -> Option<usize> {
        self.boundaries.provider_turn(turn_id)
    }

    fn turn_is_open(&self) -> bool {
        self.boundaries.is_open()
    }

    fn track_tool_item(&mut self, ts: Option<u64>, item: &ThreadItem, lifecycle: ToolLifecycle) {
        if item.run_id().is_some() {
            return;
        }
        let Some(state) = tool_item_state(&item.content) else {
            return;
        };
        if self.turn_is_open() {
            let waited_on = !self
                .item_entry(&item.id)
                .is_some_and(|position| self.entries[position].background);
            self.tool_clock
                .mark(ts, &item.id, waited_on && tool_is_active(lifecycle, state));
        }
    }

    fn push_turn(&mut self, start_ts: Option<u64>) {
        self.tool_clock = ToolClock::default();
        self.turns.push(TurnMeta {
            start_ts,
            ..TurnMeta::default()
        });
    }

    fn push_entry(
        &mut self,
        id: impl Into<String>,
        turn: usize,
        ts: Option<u64>,
        content: EntryContent,
    ) {
        self.entries.push(Arc::new(TimelineEntry {
            id: id.into(),
            content,
            ts,
            finished_ts: None,
            background: false,
            turn,
            agents: Vec::new(),
        }));
    }

    fn push_synthetic(&mut self, prefix: &str, ts: Option<u64>, content: EntryContent) {
        let turn = self.ensure_turn();
        self.push_synthetic_in_turn(prefix, turn, ts, content);
    }

    fn push_synthetic_in_turn(
        &mut self,
        prefix: &str,
        turn: usize,
        ts: Option<u64>,
        content: EntryContent,
    ) {
        let id = self.synthetic_id(prefix, ts);
        self.push_entry(id, turn, ts, content);
    }

    fn push_rewound(&mut self, ts: Option<u64>, rewound: Rewound) {
        let Some(turn) = self.boundaries.current() else {
            return;
        };
        self.push_synthetic_in_turn(
            "rewound",
            turn,
            ts,
            EntryContent::Rewound(Box::new(rewound)),
        );
    }

    fn rewind_conversation(&mut self, cut: &RewindCut, rewound: &mut Rewound) {
        let from = match &cut.steer {
            Some(steer) => self
                .entries
                .iter()
                .position(|entry| entry.id == *steer && entry.turn == cut.turn),
            None => None,
        }
        .unwrap_or_else(|| {
            let turn = cut.turn + usize::from(cut.steer.is_some());
            self.entries
                .iter()
                .position(|entry| entry.turn >= turn)
                .unwrap_or(self.entries.len())
        });
        rewound.removed = self.entries.split_off(from);
        self.reindex_entries();
        self.last_prompts = [None; 2];
        self.awaiting_first_request = false;
        self.settle_dual_holder();
        let kept = cut.turn + usize::from(cut.steer.is_some());
        rewound.removed_meta = self.turns.split_off(kept.min(self.turns.len()));
        rewound.removed_turns = rewound.removed_meta.len();
        if cut.steer.is_some()
            && let Some(turn) = self.turns.get_mut(cut.turn)
        {
            rewound.cut_steers = Some((cut.turn, turn.steer_checkpoints.clone()));
            let removed = &rewound.removed;
            turn.steer_checkpoints
                .retain(|(id, _)| !removed.iter().any(|entry| entry.id == *id));
            turn.running = false;
        }
        self.tool_clock = ToolClock::default();
        self.clear_running_state();
        self.plan_steps.clear();
        self.plan_explanation = None;
        self.usage = None;
        self.last_turn_status = self.turns.last().and_then(|turn| turn.status);
        self.committed_file_change_items
            .retain(|item_id| self.entries.iter().any(|entry| entry.id == *item_id));
    }

    fn undo_rewind(&mut self, checkpoint_id: &str) {
        let Some(position) = self.entries.iter().rposition(|entry| {
            matches!(&entry.content, EntryContent::Rewound(rewound)
                if rewound.checkpoint_id == checkpoint_id && rewound.undo_token.is_some())
        }) else {
            return;
        };
        let divider = self.entries.remove(position);
        let EntryContent::Rewound(rewound) = &divider.content else {
            unreachable!("the position holds a rewind divider");
        };
        let rewound = (**rewound).clone();
        self.undo_open = false;
        let divider_turn = divider.turn;
        let notes: Vec<_> = self
            .entries
            .extract_if(.., |entry| entry.turn >= divider_turn)
            .collect();
        self.turns.truncate(divider_turn);
        if let Some((turn, steers)) = rewound.cut_steers
            && let Some(turn) = self.turns.get_mut(turn)
        {
            turn.steer_checkpoints = steers;
        }
        self.turns.extend(rewound.removed_meta);
        self.entries.extend(rewound.removed);
        let last = self.turns.len().saturating_sub(1);
        self.entries.extend(notes.into_iter().map(|mut entry| {
            Arc::make_mut(&mut entry).turn = last;
            entry
        }));
        self.reindex_entries();
        self.settle_dual_holder();
        self.tool_clock = ToolClock::default();
        self.last_turn_status = self.turns.last().and_then(|turn| turn.status);
    }

    fn close_undo(&mut self) {
        if !std::mem::take(&mut self.undo_open) {
            return;
        }
        if let Some(entry) = self.entries.iter_mut().rev().find(|entry| {
            matches!(&entry.content, EntryContent::Rewound(rewound) if rewound.undo_token.is_some())
        }) && let EntryContent::Rewound(rewound) = &mut Arc::make_mut(entry).content
        {
            rewound.undo_token = None;
        }
    }

    fn push_rewind_failure(
        &mut self,
        ts: Option<u64>,
        checkpoint_id: &str,
        mode: Option<agent::RewindMode>,
        failure: &agent::RewindFailure,
    ) {
        let Some(turn) = self.boundaries.current() else {
            return;
        };
        self.push_synthetic_in_turn(
            "rewind-failed",
            turn,
            ts,
            EntryContent::RewindFailed {
                checkpoint_id: checkpoint_id.to_owned(),
                mode,
                failure: failure.clone(),
            },
        );
    }

    fn ensure_turn(&self) -> usize {
        self.boundaries
            .current()
            .expect("the turn-opening policy supplied a turn")
    }

    fn begin_user_turn(&mut self) -> usize {
        self.turn_retry = None;
        self.ensure_turn()
    }

    fn synthetic_id(&mut self, prefix: &str, ts: Option<u64>) -> String {
        let mut next = self.next_synthetic_id;
        let id = synthetic_entry_id(prefix, ts, &mut next, |id| self.first_entry(id).is_some());
        self.next_synthetic_id = next;
        id
    }

    fn refresh_partial_turn_changes(&mut self, turn: usize) {
        if self.turns[turn]
            .changes
            .as_ref()
            .is_some_and(|changes| changes.completeness == ChangeCompleteness::Exact)
        {
            return;
        }
        let fragments = self.entries.iter().filter_map(|entry| {
            if entry.turn != turn || !self.committed_file_change_items.contains(&entry.id) {
                return None;
            }
            match &entry.content {
                EntryContent::Item(ItemContent::FileChange { changes, .. }) => {
                    Some(changes.as_slice())
                }
                _ => None,
            }
        });
        let changes = merge_file_changes_by_path(fragments.flatten());
        self.turns[turn].changes = Some(TurnChangeSet {
            changes,
            completeness: ChangeCompleteness::Partial,
        });
    }

    fn item_turn(&mut self, item_id: &str) -> Option<usize> {
        self.last_entry(item_id)
            .map(|position| self.entries[position].turn)
    }

    fn upsert_item(&mut self, ts: Option<u64>, item: &ThreadItem, lifecycle: ToolLifecycle) {
        if let Some(run_id) = item.run_id() {
            self.upsert_run_agent(ts, run_id, item, lifecycle);
            return;
        }
        if item.parent_item_id.is_some() {
            return;
        }
        let incoming = EntryContent::Item(item.content.clone());
        if let Some(position) = self.item_entry(&item.id) {
            let entry = Arc::make_mut(&mut self.entries[position]);
            entry.content = merge_content(
                std::mem::replace(&mut entry.content, incoming.clone()),
                incoming,
            );
        } else {
            let turn = if matches!(
                incoming,
                EntryContent::Item(ItemContent::UserMessage { .. })
            ) {
                self.close_undo();
                self.begin_user_turn()
            } else {
                self.ensure_turn()
            };
            self.push_entry(item.id.clone(), turn, ts, incoming);
        }
    }

    fn run_launch_unheld(&mut self, item: &ThreadItem) -> bool {
        matches!(
            item.content,
            ItemContent::ToolCall {
                workflow: Some(_),
                ..
            }
        ) && self.item_entry(&item.id).is_none()
    }

    fn upsert_run_agent(
        &mut self,
        ts: Option<u64>,
        run_id: &str,
        item: &ThreadItem,
        lifecycle: ToolLifecycle,
    ) {
        let Some(position) = self.last_entry(run_id) else {
            return;
        };
        let agents = &mut Arc::make_mut(&mut self.entries[position]).agents;
        let mut incoming = RunAgent {
            id: item.id.clone(),
            content: item.content.clone(),
            ts: None,
            finished_ts: ts.filter(|_| lifecycle == ToolLifecycle::Completed),
        };
        incoming.ts = ts.filter(|_| incoming.place().is_some_and(|place| !place.queued));
        let index = |id: &str| RunPlace::index_of(run_id, id).unwrap_or(u64::MAX);
        match agents.iter_mut().find(|agent| agent.id == item.id) {
            Some(known) => {
                let content = std::mem::replace(&mut known.content, incoming.content.clone());
                known.content = merge_item(content, incoming.content);
                known.ts = known.ts.or(incoming.ts);
                known.finished_ts = incoming.finished_ts;
            }
            None => {
                let at = agents.partition_point(|agent| index(&agent.id) <= index(&incoming.id));
                agents.insert(at, incoming);
            }
        }
    }

    fn request_steer(
        &mut self,
        ts: Option<u64>,
        request_id: &str,
        text: &str,
        attachments: &[String],
    ) {
        if self.first_entry(request_id).is_some() {
            return;
        }
        self.close_undo();
        let turn = self.ensure_turn();
        self.push_entry(
            request_id,
            turn,
            ts,
            EntryContent::Steer {
                text: text.to_owned(),
                status: SteeringStatus::Pending,
                attachments: attachments.to_vec(),
            },
        );
    }

    fn accept_steer(&mut self, request_id: &str, target: Option<usize>) {
        let Some(position) = self.first_entry(request_id) else {
            return;
        };
        if !matches!(
            self.entries[position].content,
            EntryContent::Steer {
                status: SteeringStatus::Pending,
                ..
            }
        ) {
            return;
        }

        let mut entry = self.entries.remove(position);
        self.reindex_entries();
        if let EntryContent::Steer {
            status: status @ SteeringStatus::Pending,
            ..
        } = &mut Arc::make_mut(&mut entry).content
        {
            *status = SteeringStatus::Accepted;
        }
        if let Some(turn) = target {
            Arc::make_mut(&mut entry).turn = turn;
        }
        self.entries.push(entry);
    }

    fn reject_steer(&mut self, request_id: &str) {
        self.entries.retain(|entry| {
            entry.id != request_id
                || !matches!(
                    entry.content,
                    EntryContent::Steer {
                        status: SteeringStatus::Pending,
                        ..
                    }
                )
        });
        self.reindex_entries();
    }

    fn apply_delta(&mut self, ts: Option<u64>, item_id: &str, kind: DeltaKind, text: &str) {
        let current_turn = self.boundaries.current();
        if let Some(position) = self.last_entry(item_id).filter(|&position| {
            let entry = &self.entries[position];
            entry.background || Some(entry.turn) == current_turn
        }) {
            let entry = Arc::make_mut(&mut self.entries[position]);
            match (&mut entry.content, kind) {
                (
                    EntryContent::Item(ItemContent::AssistantMessage { text: existing, .. }),
                    DeltaKind::AssistantText,
                )
                | (
                    EntryContent::Item(ItemContent::Plan { markdown: existing }),
                    DeltaKind::AssistantText,
                )
                | (
                    EntryContent::Item(ItemContent::Reasoning { text: existing }),
                    DeltaKind::ReasoningText,
                ) => {
                    existing.push_str(text);
                }
                (
                    EntryContent::Item(ItemContent::CommandExecution { output, .. }),
                    DeltaKind::CommandOutput,
                ) => {
                    output.push_str(text);
                }
                _ => log::warn!("delta kind {kind:?} does not match item {item_id}"),
            }
            return;
        }
        let content = match kind {
            DeltaKind::AssistantText => EntryContent::Item(ItemContent::AssistantMessage {
                text: text.into(),
                summarized: false,
            }),
            DeltaKind::ReasoningText => {
                EntryContent::Item(ItemContent::Reasoning { text: text.into() })
            }
            DeltaKind::CommandOutput => EntryContent::Item(ItemContent::CommandExecution {
                command: String::new(),
                input: Vec::new(),
                output: text.into(),
                exit_code: None,
                status: ItemStatus::InProgress,
            }),
        };
        let turn = self.ensure_turn();
        self.push_entry(item_id, turn, ts, content);
    }
}

pub fn is_report_result_tool(name: &str) -> bool {
    let name = agent::ToolName::parse(name);
    name.tool == "report_result" && name.server == Some(agent::McpRegistration::SERVER_NAME_CONTROL)
}

fn merge_content(existing: EntryContent, incoming: EntryContent) -> EntryContent {
    match (existing, incoming) {
        (
            EntryContent::Steer { status, .. },
            EntryContent::Item(ItemContent::UserMessage { text, attachments }),
        ) => EntryContent::Steer {
            text,
            status,
            attachments,
        },
        (EntryContent::Item(existing), EntryContent::Item(incoming)) => {
            EntryContent::Item(merge_item(existing, incoming))
        }
        (_, incoming) => incoming,
    }
}

fn merge_item(existing: ItemContent, incoming: ItemContent) -> ItemContent {
    match (existing, incoming) {
        (
            ItemContent::AssistantMessage { text: old, .. },
            ItemContent::AssistantMessage {
                text: new,
                summarized,
            },
        ) => ItemContent::AssistantMessage {
            text: merge_text(old, new),
            summarized,
        },
        (ItemContent::Reasoning { text: old }, ItemContent::Reasoning { text: new }) => {
            ItemContent::Reasoning {
                text: merge_text(old, new),
            }
        }
        (
            ItemContent::Plan { markdown: old } | ItemContent::AssistantMessage { text: old, .. },
            ItemContent::Plan { markdown: new },
        ) => ItemContent::Plan {
            markdown: merge_text(old, new),
        },
        (
            ItemContent::PlanModeEntered { reason: old },
            ItemContent::PlanModeEntered { reason: new },
        ) => ItemContent::PlanModeEntered {
            reason: new.or(old),
        },
        (
            ItemContent::CommandExecution {
                output: old_output, ..
            },
            ItemContent::CommandExecution {
                command,
                input,
                output,
                exit_code,
                status,
            },
        ) => ItemContent::CommandExecution {
            command,
            input,
            output: merge_text(old_output, output),
            exit_code,
            status,
        },
        (
            ItemContent::FileChange {
                changes: existing_changes,
                ..
            },
            ItemContent::FileChange {
                mut changes,
                status,
                output,
                command,
            },
        ) => {
            for change in &mut changes {
                if change.diff.is_none()
                    && let Some(existing_diff) = existing_changes
                        .iter()
                        .find(|existing| existing.path == change.path)
                        .and_then(|existing| existing.diff.as_ref())
                {
                    change.diff = Some(existing_diff.clone());
                }
            }
            ItemContent::FileChange {
                changes,
                status,
                output,
                command,
            }
        }
        (
            ItemContent::ToolCall {
                workflow: old_workflow,
                ..
            },
            ItemContent::ToolCall {
                image_reads,
                name,
                input,
                output,
                status,
                family,
                workflow,
            },
        ) => ItemContent::ToolCall {
            image_reads,
            name,
            input,
            output,
            status,
            family,
            workflow: workflow.or(old_workflow),
        },
        (
            ItemContent::Subagent {
                summary: old_summary,
                model: old_model,
                effort: old_effort,
                in_run: old_in_run,
                ..
            },
            ItemContent::Subagent {
                agent_type,
                description,
                status,
                summary,
                model,
                effort,
                in_run,
            },
        ) => ItemContent::Subagent {
            agent_type,
            description,
            status,
            summary: summary.or(old_summary),
            model: model.or(old_model),
            effort: effort.or(old_effort),
            in_run: in_run.or(old_in_run),
        },
        (_, incoming) => incoming,
    }
}

fn merge_text(old: String, new: String) -> String {
    if new.is_empty() || old.starts_with(new.as_str()) {
        old
    } else {
        new
    }
}

#[cfg(test)]
mod tests;

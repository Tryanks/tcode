//! Subagent discovery and transcript tailing for Google Antigravity CLI (`agy`).
//!
//! Over ACP `invoke_subagent` arrives as an ordinary `other` tool call whose
//! immediate `completed` update only acknowledges the asynchronous spawn. The
//! spawned child's state and trajectory live under Antigravity's state
//! directory (agy 1.5.14):
//!
//! - `brain/<parent>/.system_generated/subagents/<child>.json` — descriptor
//!   (`typeName`, `role`), `state` (`SUBAGENT_STATE_ALIVE` /
//!   `SUBAGENT_STATE_KILLED`), and `spawnStepIndex`.
//! - `brain/<child>/.system_generated/logs/transcript.jsonl` — step-by-step
//!   JSONL with `model`, `thinking`, `tool_calls`, `GENERIC` tool outputs, and
//!   the child's final `PLANNER_RESPONSE`.
//! - `conversations/<child>.db` — reports when a child turn ends on an error
//!   step ([`super::record`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::v1::schema as acp;
use serde::Deserialize;
use serde_json::Value;
use smol::channel::{Receiver, Sender};
use smol::future;

use super::record;
use crate::acp_session::{State, TurnEnd};
use crate::{AgentEvent, Attachment, ItemContent, ItemStatus, ThreadItem, ToolFamily, TurnStatus};

const POLL_INTERVAL: Duration = Duration::from_millis(200);

/// Metadata extracted from a parent `invoke_subagent` ACP tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SpawnedSubagent {
    pub(super) tool_call_id: String,
    pub(super) agent_type: String,
    pub(super) description: String,
    pub(super) prompt: Option<String>,
    pub(super) model: Option<String>,
}

/// Concrete child identity returned in `invoke_subagent`'s completion update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SpawnAck {
    pub(super) conversation_id: String,
    pub(super) workspace_dir: Option<PathBuf>,
}

/// Control messages sent from `Antigravity` callbacks to its background
/// watcher task.
pub(super) enum WatcherCommand {
    /// A new `invoke_subagent` call was observed on the ACP wire.
    Spawned(SpawnedSubagent),
    /// The `invoke_subagent` completion update reported the child's exact id
    /// and workspace path.
    SpawnBound { tool_call_id: String, ack: SpawnAck },
    /// An `invoke_subagent` call failed before matching a child file.
    SpawnFailed(String),
    /// A parent `send_message` call targeted `recipient` (possibly a subagent).
    MessageSent {
        recipient: String,
        message: Option<String>,
    },
    /// Sync `proactive.seen` to the latest SQLite step index (e.g. after an
    /// interrupted proactive turn so any late step does not bleed into the
    /// next turn).
    SyncSeen,
    /// Wake the watcher immediately (e.g. `manage_subagents` killed a child or
    /// a proactive `usage_update` arrived).
    Wake,
    /// The session is closing: settle any still-running subagents as
    /// interrupted, flush pending output, and stop.
    Close,
}

/// Shared proactive-turn coordination between `Antigravity` callbacks
/// and the session's watcher. Acquire `State` before `ProactiveTracker`
/// whenever both locks are taken.
#[derive(Default)]
pub(super) struct ProactiveTracker {
    pub(super) active: Option<ActiveProactive>,
    pub(super) seen: Option<i64>,
    /// Whether a subagent of the session runs, as the watcher last found;
    /// the parent says nothing while one works ([`super::watchdog`]).
    pub(super) subagents_running: bool,
    /// Tool calls that stayed pending/in-progress after a completed turn
    /// (e.g. `IsDaemon: true` commands or `schedule` timers).
    pub(super) backgrounded_tools: HashSet<String>,
}

impl ProactiveTracker {
    /// Mark open tools of `turn_id` as backgrounded when a turn completes
    /// without waiting for them, returning the canonical events to emit before
    /// `TurnCompleted`.
    pub(super) fn background_open_tools(
        &mut self,
        state: &State,
        turn_id: &str,
        status: TurnStatus,
    ) -> Vec<AgentEvent> {
        if status != TurnStatus::Completed {
            return Vec::new();
        }
        let mut events = Vec::new();
        for item_id in state.open_turn_tools(turn_id) {
            // `ask_question` stays `in_progress` across `end_turn` while
            // Antigravity waits for the user's next turn to answer it; it is
            // not a running background task.
            if state.tool_title(&item_id) == Some("Run ask_question") {
                continue;
            }
            if self.backgrounded_tools.insert(item_id.clone()) {
                events.push(AgentEvent::ItemBackgrounded {
                    item_id,
                    parent_item_id: None,
                });
            }
        }
        if !events.is_empty() {
            events.push(AgentEvent::BackgroundTasksChanged {
                count: self.backgrounded_tools.len(),
            });
        }
        events
    }

    /// Settle a previously backgrounded tool once its terminal update arrives.
    pub(super) fn settle_backgrounded_tool(&mut self, item_id: &str) -> Option<AgentEvent> {
        self.backgrounded_tools
            .remove(item_id)
            .then(|| AgentEvent::BackgroundTasksChanged {
                count: self.backgrounded_tools.len(),
            })
    }
}

pub(super) struct ActiveProactive {
    pub(super) turn_id: String,
    pub(super) since: Option<i64>,
    /// True once a `usage_update` arrived after the latest tool call, so the
    /// watcher may check for the terminal transcript step on disk.
    pub(super) usage_seen: bool,
}

/// Parse an ACP `tool_call` notification as an Antigravity `invoke_subagent`
/// spawn.
pub(super) fn parse_spawn(call: &acp::ToolCall) -> Option<SpawnedSubagent> {
    if call.title != "Run invoke_subagent" {
        return None;
    }
    parse_spawn_input(&call.tool_call_id.0, call.raw_input.as_ref()?)
}

fn parse_spawn_input(tool_call_id: &str, raw_input: &Value) -> Option<SpawnedSubagent> {
    let input = raw_input.as_object()?;
    let agent_type = input
        .get("TypeName")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())?
        .to_owned();
    let prompt = input
        .get("Prompt")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned);
    let role = input
        .get("Role")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(|value| value.trim().to_owned());
    let description = role
        .or_else(|| {
            prompt
                .as_deref()
                .and_then(|text| text.lines().find(|line| !line.trim().is_empty()))
                .map(|line| line.trim().to_owned())
        })
        .unwrap_or_else(|| agent_type.clone());
    let model = input
        .get("Model")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty() && *value != "inherit")
        .map(str::to_owned);
    Some(SpawnedSubagent {
        tool_call_id: tool_call_id.to_owned(),
        agent_type,
        description,
        prompt,
        model,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpawnAckPayload {
    conversation_id: String,
    #[serde(default)]
    workspace_uris: Vec<String>,
}

/// Extract the spawned child's `conversationId` and workspace path from an
/// `invoke_subagent` completion update (ACP `content` / `raw_output`).
pub(super) fn parse_spawn_ack(
    content: Option<&[acp::ToolCallContent]>,
    raw_output: Option<&Value>,
) -> Option<SpawnAck> {
    if let Some(raw) = raw_output {
        if let Some(ack) = parse_spawn_ack_value(raw) {
            return Some(ack);
        }
        if let Some(text) = raw.as_str()
            && let Some(ack) = parse_spawn_ack_text(text)
        {
            return Some(ack);
        }
    }
    for block in content.into_iter().flatten() {
        let acp::ToolCallContent::Content(content) = block else {
            continue;
        };
        if let acp::ContentBlock::Text(text) = &content.content
            && let Some(ack) = parse_spawn_ack_text(&text.text)
        {
            return Some(ack);
        }
    }
    None
}

fn parse_spawn_ack_value(value: &Value) -> Option<SpawnAck> {
    let payload: SpawnAckPayload = serde_json::from_value(value.clone()).ok()?;
    let conversation_id = payload.conversation_id.trim().to_owned();
    if conversation_id.is_empty() {
        return None;
    }
    let workspace_dir = first_workspace_dir(&payload.workspace_uris);
    Some(SpawnAck {
        conversation_id,
        workspace_dir,
    })
}

fn parse_spawn_ack_text(text: &str) -> Option<SpawnAck> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end <= start {
        return None;
    }
    let payload: SpawnAckPayload = serde_json::from_str(&text[start..=end]).ok()?;
    let conversation_id = payload.conversation_id.trim().to_owned();
    if conversation_id.is_empty() {
        return None;
    }
    let workspace_dir = first_workspace_dir(&payload.workspace_uris);
    Some(SpawnAck {
        conversation_id,
        workspace_dir,
    })
}

fn first_workspace_dir(uris: &[String]) -> Option<PathBuf> {
    uris.iter().find_map(|uri| {
        url::Url::parse(uri)
            .ok()
            .and_then(|url| url.to_file_path().ok())
    })
}

/// Extract `(recipient, message)` from a parent `send_message` ACP tool call.
pub(super) fn parse_send_message(call: &acp::ToolCall) -> Option<(String, Option<String>)> {
    if call.title != "Run send_message" {
        return None;
    }
    parse_send_message_input(call.raw_input.as_ref()?)
}

pub(super) fn parse_send_message_input(raw_input: &Value) -> Option<(String, Option<String>)> {
    let input = raw_input.as_object()?;
    let recipient = input
        .get("Recipient")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())?
        .to_owned();
    let message = input
        .get("Message")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned);
    Some((recipient, message))
}

/// Whether `call` is a parent `manage_subagents` call (e.g. kill).
pub(super) fn is_manage_subagents(call: &acp::ToolCall) -> bool {
    call.title == "Run manage_subagents"
}

/// Initial canonical `Subagent` item emitted when `invoke_subagent` starts,
/// plus the child's opening `UserMessage` item carrying the spawn prompt.
pub(super) fn spawn_events(spawn: &SpawnedSubagent) -> Vec<AgentEvent> {
    spawn_events_with_owner(spawn, None)
}

fn spawn_events_with_owner(
    spawn: &SpawnedSubagent,
    owner_item_id: Option<String>,
) -> Vec<AgentEvent> {
    let mut events = vec![AgentEvent::ItemStarted(ThreadItem {
        id: spawn.tool_call_id.clone(),
        parent_item_id: owner_item_id,
        content: ItemContent::Subagent {
            agent_type: spawn.agent_type.clone(),
            description: spawn.description.clone(),
            status: ItemStatus::InProgress,
            summary: None,
            model: spawn.model.clone(),
            effort: None,
        },
    })];
    if let Some(prompt) = &spawn.prompt {
        events.push(AgentEvent::ItemCompleted(ThreadItem {
            id: format!("{}:prompt", spawn.tool_call_id),
            parent_item_id: Some(spawn.tool_call_id.clone()),
            content: ItemContent::UserMessage {
                text: prompt.clone(),
                attachments: Vec::new(),
            },
        }));
    }
    events
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubagentFile {
    conversation_id: String,
    #[serde(default)]
    subagent_descriptor: SubagentDescriptor,
    #[serde(default)]
    state: String,
    #[serde(default)]
    spawn_step_index: u64,
    #[serde(default)]
    workspace_uris: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubagentDescriptor {
    #[serde(default)]
    type_name: String,
    #[serde(default)]
    role: String,
}

#[derive(Debug, Deserialize)]
struct ChildStep {
    step_index: i64,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    thinking: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<ChildToolCall>>,
    #[serde(default)]
    media: Vec<ChildMedia>,
}

#[derive(Debug, Deserialize)]
struct ChildMedia {
    #[serde(default)]
    mime_type: Option<String>,
    #[serde(default)]
    uri: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChildToolCall {
    name: String,
    #[serde(default)]
    args: Value,
}

enum PendingChildToolKind {
    Tool { name: String, input: Value },
    NestedSubagent(SpawnedSubagent),
}

struct PendingChildTool {
    id: String,
    kind: PendingChildToolKind,
}

struct BackgroundChildTool {
    tool: PendingChildTool,
    /// Set once SQLite no longer reports this step as `RUNNING`; a second poll
    /// without a transcript completion message settles it (e.g. killed via
    /// `manage_task`).
    db_settled_once: bool,
}

impl PendingChildTool {
    fn content(
        &self,
        status: ItemStatus,
        output: Option<String>,
        image_reads: Vec<Attachment>,
    ) -> ItemContent {
        match &self.kind {
            PendingChildToolKind::Tool { name, input } => {
                if name == "run_command" {
                    let command = input
                        .get("CommandLine")
                        .and_then(Value::as_str)
                        .unwrap_or("run_command")
                        .to_owned();
                    let exit_code = output.as_deref().and_then(parse_exit_code);
                    return ItemContent::CommandExecution {
                        command,
                        input: Vec::new(),
                        output: output.unwrap_or_default(),
                        exit_code,
                        status,
                    };
                }
                let family = if name == "read_file" {
                    input.get("Path").and_then(Value::as_str).map(|path| {
                        Box::new(ToolFamily::Read {
                            path: path.to_owned(),
                            first_line: input.get("StartLine").and_then(Value::as_u64),
                            note: None,
                        })
                    })
                } else {
                    None
                };
                ItemContent::ToolCall {
                    name: name.clone(),
                    input: input.clone(),
                    output,
                    status,
                    image_reads,
                    family,
                }
            }
            PendingChildToolKind::NestedSubagent(spawn) => ItemContent::Subagent {
                agent_type: spawn.agent_type.clone(),
                description: spawn.description.clone(),
                status,
                summary: output,
                model: spawn.model.clone(),
                effort: None,
            },
        }
    }
}

struct NestedSpawnBinding {
    spawn: SpawnedSubagent,
    ack: SpawnAck,
}

fn parse_exit_code(output: &str) -> Option<i32> {
    let rest = output.split("Command exited with code ").nth(1)?;
    let digits: String = rest
        .chars()
        .enumerate()
        .take_while(|&(i, c)| (i == 0 && c == '-') || c.is_ascii_digit())
        .map(|(_, c)| c)
        .collect();
    digits.parse().ok()
}

fn read_child_media(media: &ChildMedia) -> Option<Attachment> {
    if let Some(mime) = media.mime_type.as_deref()
        && !mime.starts_with("image/")
    {
        return None;
    }
    let path = url::Url::parse(media.uri.as_deref()?)
        .ok()?
        .to_file_path()
        .ok()?;
    super::read_image_file(&path, media.mime_type.as_deref())
}

struct ParsedSystemMessage {
    sender: String,
    content: String,
}

/// Parse an Antigravity `<SYSTEM_MESSAGE>` step carrying a `[Message] ...
/// sender=<id> ... content=<body>` envelope.
fn parse_system_message(raw: &str) -> Option<ParsedSystemMessage> {
    let body = raw
        .split_once("<SYSTEM_MESSAGE>")
        .map(|(_, after)| after)
        .unwrap_or(raw);
    let body = body
        .rsplit_once("</SYSTEM_MESSAGE>")
        .map(|(before, _)| before)
        .unwrap_or(body)
        .trim();
    let msg_line = body.strip_prefix("[Message]")?.trim_start();
    let after_sender = msg_line.split("sender=").nth(1)?;
    let sender = after_sender.split_whitespace().next()?.to_owned();
    let content = after_sender.split_once("content=")?.1.trim_end().to_owned();
    Some(ParsedSystemMessage { sender, content })
}

fn parse_task_step_index(sender: &str, child_id: &str) -> Option<i64> {
    sender
        .strip_prefix(child_id)?
        .strip_prefix("/task-")?
        .parse()
        .ok()
}

fn is_transient_retry_error(message: Option<&str>) -> bool {
    let Some(message) = message else {
        return false;
    };
    message.starts_with("A response attempt was discarded")
        || message.starts_with("A response attempt was blocked")
}

/// Incremental JSONL tailer and canonical mapper for one Antigravity subagent.
pub(super) struct ChildTailer {
    parent_item_id: String,
    child_id: String,
    transcript_path: PathBuf,
    db_path: PathBuf,
    mcp_servers: Arc<Mutex<Vec<String>>>,
    offset: u64,
    pending_tools: VecDeque<PendingChildTool>,
    background_tasks: HashMap<i64, BackgroundChildTool>,
    pending_parent_messages: VecDeque<String>,
    discovered_nested_spawns: Vec<NestedSpawnBinding>,
    model: Option<String>,
    last_reported: Option<String>,
    last_assistant: Option<String>,
    last_error: Option<String>,
    last_error_transient: bool,
    last_step_index: i64,
    last_error_step: Option<i64>,
    /// True when the latest `PLANNER_RESPONSE` completed with no `tool_calls`
    /// and no subsequent wakeup has arrived; combined with background-task and
    /// SQLite checks by `WatcherState::poll` to decide completion.
    planner_yielded: bool,
    saw_activity: bool,
}

impl ChildTailer {
    pub(super) fn new(
        parent_item_id: String,
        child_id: String,
        state_dir: &Path,
        initial_model: Option<String>,
        mcp_servers: Arc<Mutex<Vec<String>>>,
    ) -> Self {
        Self {
            parent_item_id,
            transcript_path: record::transcript_path(state_dir, &child_id),
            db_path: record::path(state_dir, &child_id),
            child_id,
            mcp_servers,
            offset: 0,
            pending_tools: VecDeque::new(),
            background_tasks: HashMap::new(),
            pending_parent_messages: VecDeque::new(),
            discovered_nested_spawns: Vec::new(),
            model: initial_model,
            last_reported: None,
            last_assistant: None,
            last_error: None,
            last_error_transient: false,
            last_step_index: -1,
            last_error_step: None,
            planner_yielded: false,
            saw_activity: false,
        }
    }

    fn note_parent_message(&mut self, text: String) {
        self.pending_parent_messages.push_back(text);
    }

    fn reset_for_new_turn(&mut self) {
        self.planner_yielded = false;
        self.last_reported = None;
        self.last_assistant = None;
        self.last_error = None;
        self.last_error_transient = false;
    }

    fn has_running_background_tasks(&self) -> bool {
        !self.background_tasks.is_empty()
    }

    /// Read any newly appended complete lines from the child's `transcript.jsonl`.
    pub(super) fn poll(&mut self) -> Vec<AgentEvent> {
        self.saw_activity = false;
        let Ok(mut file) = File::open(&self.transcript_path) else {
            return Vec::new();
        };
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }
        let mut reader = BufReader::new(file);
        let mut events = Vec::new();
        loop {
            let mut line = String::new();
            let Ok(read) = reader.read_line(&mut line) else {
                break;
            };
            if read == 0 {
                break;
            }
            if !line.ends_with('\n') {
                // Partial trailing write; retry on the next poll once flushed.
                break;
            }
            self.offset += read as u64;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(step) = serde_json::from_str::<ChildStep>(trimmed) {
                events.extend(self.apply_step(step));
            }
        }
        events
    }

    fn apply_step(&mut self, step: ChildStep) -> Vec<AgentEvent> {
        if step.step_index > self.last_step_index {
            self.last_step_index = step.step_index;
        }
        let mut events = Vec::new();
        match step.kind.as_str() {
            "PLANNER_RESPONSE" => {
                self.saw_activity = true;
                self.last_error = None;
                self.last_error_transient = false;
                if let Some(model) = step.model.filter(|m| !m.trim().is_empty()) {
                    self.model = Some(model);
                }
                if let Some(thinking) = step.thinking.filter(|t| !t.trim().is_empty()) {
                    events.push(AgentEvent::ItemCompleted(self.child_item(
                        format!("{}:s{}:thought", self.child_id, step.step_index),
                        ItemContent::Reasoning { text: thinking },
                    )));
                }
                let tool_calls = step.tool_calls.unwrap_or_default();
                let has_new_tools = !tool_calls.is_empty();
                if has_new_tools {
                    self.planner_yielded = false;
                    for (index, call) in tool_calls.into_iter().enumerate() {
                        let input = decode_transcript_args(&call.args);
                        let id = format!("{}:s{}:t{}", self.child_id, step.step_index, index);
                        if call.name == "invoke_subagent"
                            && let Some(spawn) = parse_spawn_input(&id, &input)
                        {
                            events.extend(spawn_events_with_owner(
                                &spawn,
                                Some(self.parent_item_id.clone()),
                            ));
                            self.pending_tools.push_back(PendingChildTool {
                                id,
                                kind: PendingChildToolKind::NestedSubagent(spawn),
                            });
                            continue;
                        }
                        if call.name == "send_message"
                            && let Some(msg) = input
                                .get("Message")
                                .and_then(Value::as_str)
                                .filter(|m| !m.trim().is_empty())
                        {
                            self.last_reported = Some(msg.to_owned());
                        }
                        let name = {
                            let servers = self
                                .mcp_servers
                                .lock()
                                .unwrap_or_else(|held| held.into_inner());
                            super::normalize_mcp_tool_name(&call.name, &servers)
                                .unwrap_or(call.name)
                        };
                        let tool = PendingChildTool {
                            id: id.clone(),
                            kind: PendingChildToolKind::Tool { name, input },
                        };
                        let content = tool.content(ItemStatus::InProgress, None, Vec::new());
                        self.pending_tools.push_back(tool);
                        events.push(AgentEvent::ItemStarted(self.child_item(id, content)));
                    }
                }
                if let Some(text) = step.content.filter(|c| !c.trim().is_empty()) {
                    self.last_assistant = Some(text.clone());
                    events.push(AgentEvent::ItemCompleted(self.child_item(
                        format!("{}:s{}:msg", self.child_id, step.step_index),
                        ItemContent::AssistantMessage {
                            text,
                            summarized: false,
                        },
                    )));
                }
                if step.status == "DONE" && !has_new_tools {
                    while let Some(tool) = self.pending_tools.pop_front() {
                        let content = tool.content(ItemStatus::Completed, None, Vec::new());
                        events.push(AgentEvent::ItemCompleted(self.child_item(tool.id, content)));
                    }
                    self.planner_yielded = true;
                }
            }
            "GENERIC" => {
                self.saw_activity = true;
                if let Some(tool) = self.pending_tools.pop_front() {
                    let output = step
                        .content
                        .filter(|c| !c.trim().is_empty())
                        .or_else(|| step.error.filter(|e| !e.trim().is_empty()));
                    if let PendingChildToolKind::NestedSubagent(spawn) = &tool.kind {
                        let ack = (step.status != "ERROR")
                            .then(|| output.as_deref().and_then(parse_spawn_ack_text))
                            .flatten();
                        if let Some(ack) = ack {
                            self.discovered_nested_spawns.push(NestedSpawnBinding {
                                spawn: spawn.clone(),
                                ack,
                            });
                        } else {
                            // A spawn that failed, or whose child cannot be
                            // named, has no transcript to follow; left open it
                            // would hold its lead's process alive.
                            let status = if step.status == "ERROR" {
                                ItemStatus::Failed
                            } else {
                                ItemStatus::Completed
                            };
                            let content = tool.content(status, output, Vec::new());
                            events
                                .push(AgentEvent::ItemCompleted(self.child_item(tool.id, content)));
                        }
                        return events;
                    }
                    let image_reads: Vec<Attachment> =
                        step.media.iter().filter_map(read_child_media).collect();
                    if step.status == "RUNNING" {
                        let content = tool.content(ItemStatus::InProgress, output, image_reads);
                        let item_id = tool.id.clone();
                        events.push(AgentEvent::ItemUpdated(
                            self.child_item(item_id.clone(), content),
                        ));
                        events.push(AgentEvent::ItemBackgrounded {
                            item_id,
                            parent_item_id: Some(self.parent_item_id.clone()),
                        });
                        self.background_tasks.insert(
                            step.step_index,
                            BackgroundChildTool {
                                tool,
                                db_settled_once: false,
                            },
                        );
                    } else {
                        let status = if step.status == "ERROR" {
                            ItemStatus::Failed
                        } else {
                            ItemStatus::Completed
                        };
                        let content = tool.content(status, output, image_reads);
                        events.push(AgentEvent::ItemCompleted(self.child_item(tool.id, content)));
                    }
                }
            }
            "SYSTEM_MESSAGE" => {
                if step.step_index == 0 {
                    return events;
                }
                let Some(parsed) = step.content.as_deref().and_then(parse_system_message) else {
                    return events;
                };
                if let Some(task_step) = parse_task_step_index(&parsed.sender, &self.child_id) {
                    self.saw_activity = true;
                    self.planner_yielded = false;
                    if let Some((_, result_body)) =
                        parsed.content.split_once("finished with result:")
                        && let Some(bg) = self.background_tasks.remove(&task_step)
                    {
                        let trimmed = result_body.trim();
                        let output = (!trimmed.is_empty()).then(|| trimmed.to_owned());
                        let content = bg.tool.content(ItemStatus::Completed, output, Vec::new());
                        events.push(AgentEvent::ItemCompleted(
                            self.child_item(bg.tool.id, content),
                        ));
                    }
                } else if !parsed.content.trim().is_empty() {
                    // A wakeup message from the parent or a peer subagent
                    // begins a new turn of work.
                    self.saw_activity = true;
                    self.reset_for_new_turn();
                    let duplicate = self
                        .pending_parent_messages
                        .front()
                        .is_some_and(|expected| expected.trim() == parsed.content.trim());
                    if duplicate {
                        self.pending_parent_messages.pop_front();
                    } else {
                        events.push(AgentEvent::ItemCompleted(self.child_item(
                            format!("{}:s{}:msg-in", self.child_id, step.step_index),
                            ItemContent::UserMessage {
                                text: parsed.content,
                                attachments: Vec::new(),
                            },
                        )));
                    }
                }
            }
            "ERROR_MESSAGE" => {
                let message = step
                    .error
                    .filter(|e| !e.trim().is_empty())
                    .or_else(|| step.content.filter(|c| !c.trim().is_empty()));
                self.last_error_transient = is_transient_retry_error(message.as_deref());
                self.last_error = message;
            }
            _ => {}
        }
        events
    }

    /// Reconcile tracked background tasks with SQLite step status so tasks
    /// stopped without a `finished with result:` message (e.g. via
    /// `manage_task` kill) do not keep the child in progress indefinitely.
    fn reconcile_background_tasks(&mut self, db: Option<&record::RecordState>) -> Vec<AgentEvent> {
        let Some(state) = db else {
            return Vec::new();
        };
        let Some(last) = state.last else {
            return Vec::new();
        };
        if last.index < self.last_step_index {
            return Vec::new();
        }
        let mut settled_keys = Vec::new();
        for (&step_idx, bg) in &mut self.background_tasks {
            if step_idx <= last.index && !state.running_steps.contains(&step_idx) {
                if bg.db_settled_once {
                    settled_keys.push(step_idx);
                } else {
                    // Wait one poll cycle so a trailing `SYSTEM_MESSAGE` with
                    // the task output can land before settling from SQLite.
                    bg.db_settled_once = true;
                }
            } else {
                bg.db_settled_once = false;
            }
        }
        let mut events = Vec::new();
        for key in settled_keys {
            if let Some(bg) = self.background_tasks.remove(&key) {
                let content = bg.tool.content(ItemStatus::Completed, None, Vec::new());
                events.push(AgentEvent::ItemCompleted(
                    self.child_item(bg.tool.id, content),
                ));
            }
        }
        events
    }

    fn finish_open_tools_interrupted(&mut self) -> Vec<AgentEvent> {
        let mut events = Vec::new();
        while let Some(tool) = self.pending_tools.pop_front() {
            let content = tool.content(ItemStatus::Interrupted, None, Vec::new());
            events.push(AgentEvent::ItemCompleted(self.child_item(tool.id, content)));
        }
        let mut bg_keys: Vec<i64> = self.background_tasks.keys().copied().collect();
        bg_keys.sort_unstable();
        for key in bg_keys {
            if let Some(bg) = self.background_tasks.remove(&key) {
                let content = bg.tool.content(ItemStatus::Interrupted, None, Vec::new());
                events.push(AgentEvent::ItemCompleted(
                    self.child_item(bg.tool.id, content),
                ));
            }
        }
        events
    }

    fn child_item(&self, id: String, content: ItemContent) -> ThreadItem {
        ThreadItem {
            id,
            parent_item_id: Some(self.parent_item_id.clone()),
            content,
        }
    }

    fn summary(&self) -> Option<String> {
        self.last_reported
            .clone()
            .or_else(|| self.last_assistant.clone())
    }

    fn failure_summary(&self) -> Option<String> {
        self.last_error.clone().or_else(|| self.summary())
    }

    fn failed_in_db(&mut self, db: Option<&record::RecordState>) -> bool {
        let Some(last) = db.and_then(|state| state.last) else {
            return false;
        };
        if last.error
            && last.index >= self.last_step_index
            && self.last_error_step != Some(last.index)
        {
            self.last_error_step = Some(last.index);
            true
        } else {
            false
        }
    }
}

/// `agy` 1.5.14 serializes each tool argument in `transcript.jsonl` as a
/// JSON-encoded string (e.g. `{"Path": "\"/repo/a.txt\""}`, `{"DurationSeconds": "10"}`).
/// Unwrap JSON-encoded strings back into structured values for display,
/// including strings truncated mid-value by `transcript.jsonl` with a trailing
/// `\n<truncated N bytes>` marker.
fn decode_transcript_args(raw: &Value) -> Value {
    match raw {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| {
                    let decoded = match value.as_str() {
                        Some(text) => serde_json::from_str::<Value>(text)
                            .ok()
                            .or_else(|| decode_truncated_json_string(text).map(Value::String))
                            .unwrap_or_else(|| value.clone()),
                        None => value.clone(),
                    };
                    (key.clone(), decoded)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

fn decode_truncated_json_string(text: &str) -> Option<String> {
    let rest = text.strip_prefix('"')?;
    let (body, suffix) = rest.split_once("\n<truncated ")?;
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(esc) = chars.next() else {
            break;
        };
        match esc {
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            '/' => out.push('/'),
            'b' => out.push('\u{0008}'),
            'f' => out.push('\u{000C}'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'u' => {
                let mut hex = String::with_capacity(4);
                for _ in 0..4 {
                    if let Some(digit) = chars.next() {
                        hex.push(digit);
                    }
                }
                if hex.len() < 4 {
                    break;
                }
                let Ok(code) = u16::from_str_radix(&hex, 16) else {
                    break;
                };
                if (0xD800..=0xDBFF).contains(&code) {
                    if chars.next() == Some('\\') && chars.next() == Some('u') {
                        let mut low_hex = String::with_capacity(4);
                        for _ in 0..4 {
                            if let Some(digit) = chars.next() {
                                low_hex.push(digit);
                            }
                        }
                        if low_hex.len() == 4
                            && let Ok(low) = u16::from_str_radix(&low_hex, 16)
                            && let Some(decoded) =
                                char::decode_utf16([code, low]).next().and_then(Result::ok)
                        {
                            out.push(decoded);
                        }
                    }
                } else if let Some(decoded) = char::from_u32(u32::from(code)) {
                    out.push(decoded);
                }
            }
            other => out.push(other),
        }
    }
    out.push_str("\n<truncated ");
    out.push_str(suffix);
    Some(out)
}

struct TrackedSubagent {
    tool_call_id: String,
    /// `None` for direct children of the root session; `Some(parent_tool_call_id)`
    /// for nested subagents spawned by another subagent.
    owner_item_id: Option<String>,
    owner_conversation_id: String,
    agent_type: String,
    description: String,
    status: ItemStatus,
    alive_on_disk: bool,
    model: Option<String>,
    cwd: PathBuf,
    worktree_announced: bool,
    tailer: ChildTailer,
    followup_seq: u64,
}

impl TrackedSubagent {
    fn snapshot(&self, status: ItemStatus, summary: Option<String>) -> ThreadItem {
        ThreadItem {
            id: self.tool_call_id.clone(),
            parent_item_id: self.owner_item_id.clone(),
            content: ItemContent::Subagent {
                agent_type: self.agent_type.clone(),
                description: self.description.clone(),
                status,
                summary,
                model: self.tailer.model.clone().or_else(|| self.model.clone()),
                effort: None,
            },
        }
    }
}

/// Stateful coordinator driven by [`run_watcher`].
pub(super) struct WatcherState {
    state_dir: PathBuf,
    parent_session_id: String,
    parent_cwd: PathBuf,
    mcp_servers: Arc<Mutex<Vec<String>>>,
    /// Child conversation ids already present on disk when the session started,
    /// so a resumed session does not pair historical subagents with new spawns.
    ignored_children: HashSet<String>,
    /// Parent `invoke_subagent` calls waiting for their `<child>.json` or
    /// completion ack to bind a child conversation id.
    unmatched_spawns: VecDeque<SpawnedSubagent>,
    /// Active or completed tracked subagents keyed by child conversation id.
    children: HashMap<String, TrackedSubagent>,
}

impl WatcherState {
    #[cfg(test)]
    pub(super) fn new(state_dir: PathBuf, parent_session_id: String) -> Self {
        Self::with_mcp_servers(
            state_dir,
            parent_session_id,
            PathBuf::from("/repo"),
            Arc::default(),
        )
    }

    pub(super) fn with_mcp_servers(
        state_dir: PathBuf,
        parent_session_id: String,
        parent_cwd: PathBuf,
        mcp_servers: Arc<Mutex<Vec<String>>>,
    ) -> Self {
        let ignored_children = read_subagent_files(&state_dir, &parent_session_id)
            .into_iter()
            .map(|file| file.conversation_id)
            .collect();
        Self {
            state_dir,
            parent_session_id,
            parent_cwd,
            mcp_servers,
            ignored_children,
            unmatched_spawns: VecDeque::new(),
            children: HashMap::new(),
        }
    }

    pub(super) fn has_active_subagents(&self) -> bool {
        !self.unmatched_spawns.is_empty()
            || self
                .children
                .values()
                .any(|child| child.status == ItemStatus::InProgress)
    }

    /// Whether any tracked subagent has not been killed on disk, so a parent
    /// turn waiting on background/peer wakeups keeps polling for reactivations.
    pub(super) fn has_alive_subagents(&self) -> bool {
        self.children.values().any(|child| child.alive_on_disk)
    }

    pub(super) fn on_spawn(&mut self, spawn: SpawnedSubagent) {
        self.unmatched_spawns.push_back(spawn);
    }

    /// Bind an `invoke_subagent` call to the exact `conversationId` returned in
    /// its completion update, announcing any worktree move immediately.
    pub(super) fn on_spawn_bound(&mut self, tool_call_id: &str, ack: SpawnAck) -> Vec<AgentEvent> {
        let mut events = Vec::new();
        if let Some(child) = self.children.get_mut(&ack.conversation_id) {
            if let Some(dir) = ack.workspace_dir {
                events.extend(Self::maybe_announce_worktree(child, dir));
            }
            return events;
        }
        let Some(index) = self
            .unmatched_spawns
            .iter()
            .position(|spawn| spawn.tool_call_id == tool_call_id)
        else {
            return events;
        };
        let Some(spawn) = self.unmatched_spawns.remove(index) else {
            return events;
        };
        let owner_cwd = self.parent_cwd.clone();
        let owner_conv = self.parent_session_id.clone();
        events.extend(self.register_child(
            ack.conversation_id,
            spawn,
            None,
            owner_conv,
            owner_cwd,
            ack.workspace_dir,
        ));
        events
    }

    pub(super) fn on_spawn_failed(&mut self, tool_call_id: &str) {
        self.unmatched_spawns
            .retain(|spawn| spawn.tool_call_id != tool_call_id);
    }

    fn register_child(
        &mut self,
        conversation_id: String,
        spawn: SpawnedSubagent,
        owner_item_id: Option<String>,
        owner_conversation_id: String,
        owner_cwd: PathBuf,
        workspace_dir: Option<PathBuf>,
    ) -> Vec<AgentEvent> {
        let tailer = ChildTailer::new(
            spawn.tool_call_id.clone(),
            conversation_id.clone(),
            &self.state_dir,
            spawn.model.clone(),
            self.mcp_servers.clone(),
        );
        let mut child = TrackedSubagent {
            tool_call_id: spawn.tool_call_id,
            owner_item_id,
            owner_conversation_id,
            agent_type: spawn.agent_type,
            description: spawn.description,
            status: ItemStatus::InProgress,
            alive_on_disk: true,
            model: spawn.model,
            cwd: owner_cwd,
            worktree_announced: false,
            tailer,
            followup_seq: 0,
        };
        let events = workspace_dir
            .map(|dir| Self::maybe_announce_worktree(&mut child, dir))
            .unwrap_or_default();
        self.children.insert(conversation_id, child);
        events
    }

    fn maybe_announce_worktree(child: &mut TrackedSubagent, dir: PathBuf) -> Vec<AgentEvent> {
        if child.worktree_announced || dir == child.cwd {
            return Vec::new();
        }
        let from = child.cwd.clone();
        child.cwd = dir.clone();
        child.worktree_announced = true;
        vec![AgentEvent::SessionMoved {
            from,
            to: dir,
            parent_item_id: Some(child.tool_call_id.clone()),
        }]
    }

    /// Close any still-running matched subagents and unmatched spawns as
    /// interrupted when the session closes so their mirrors do not stay open.
    pub(super) fn finish_all_interrupted(&mut self) -> Vec<AgentEvent> {
        let mut events = Vec::new();
        for child in self.children.values_mut() {
            if child.status == ItemStatus::InProgress {
                events.extend(child.tailer.finish_open_tools_interrupted());
                child.status = ItemStatus::Interrupted;
                let summary = child.tailer.summary();
                events.push(AgentEvent::ItemCompleted(
                    child.snapshot(ItemStatus::Interrupted, summary),
                ));
            }
        }
        for spawn in self.unmatched_spawns.drain(..) {
            events.push(AgentEvent::ItemCompleted(ThreadItem {
                id: spawn.tool_call_id,
                parent_item_id: None,
                content: ItemContent::Subagent {
                    agent_type: spawn.agent_type,
                    description: spawn.description,
                    status: ItemStatus::Interrupted,
                    summary: None,
                    model: spawn.model,
                    effort: None,
                },
            }));
        }
        events
    }

    pub(super) fn on_message_sent(
        &mut self,
        recipient: &str,
        message: Option<String>,
    ) -> Vec<AgentEvent> {
        let Some(child) = self.children.get_mut(recipient) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        if child.status != ItemStatus::InProgress {
            child.status = ItemStatus::InProgress;
            child.tailer.reset_for_new_turn();
            events.push(AgentEvent::ItemUpdated(
                child.snapshot(ItemStatus::InProgress, None),
            ));
        }
        if let Some(text) = message {
            child.tailer.note_parent_message(text.clone());
            child.followup_seq += 1;
            events.push(AgentEvent::ItemCompleted(ThreadItem {
                id: format!("{}:followup-{}", child.tool_call_id, child.followup_seq),
                parent_item_id: Some(child.tool_call_id.clone()),
                content: ItemContent::UserMessage {
                    text,
                    attachments: Vec::new(),
                },
            }));
        }
        events
    }

    /// Discover newly spawned child files, tail transcripts, and emit child
    /// events followed by any parent `Subagent` status transitions.
    pub(super) fn poll(&mut self) -> Vec<AgentEvent> {
        let mut events = Vec::new();
        let mut states_by_id: HashMap<String, String> = HashMap::new();
        let mut workspaces_by_id: HashMap<String, PathBuf> = HashMap::new();

        // Scan the root session's subagents directory plus any tracked child's
        // subagents directory (for nested subagent state updates).
        let mut scan_parents = vec![self.parent_session_id.clone()];
        scan_parents.extend(self.children.keys().cloned());

        for parent_id in scan_parents {
            let is_root = parent_id == self.parent_session_id;
            for file in read_subagent_files(&self.state_dir, &parent_id) {
                states_by_id.insert(file.conversation_id.clone(), file.state.clone());
                if let Some(dir) = first_workspace_dir(&file.workspace_uris) {
                    workspaces_by_id.insert(file.conversation_id.clone(), dir);
                }
                if !is_root
                    || self.ignored_children.contains(&file.conversation_id)
                    || self.children.contains_key(&file.conversation_id)
                {
                    continue;
                }
                if let Some(spawn) = self.take_matching_spawn(&file) {
                    let workspace_dir = first_workspace_dir(&file.workspace_uris);
                    let owner_cwd = self.parent_cwd.clone();
                    let owner_conv = self.parent_session_id.clone();
                    events.extend(self.register_child(
                        file.conversation_id,
                        spawn,
                        None,
                        owner_conv,
                        owner_cwd,
                        workspace_dir,
                    ));
                }
            }
        }

        // First pass: poll transcripts, reconcile SQLite state, and collect any
        // newly discovered nested subagent spawns.
        let mut nested_to_register = Vec::new();
        let mut db_states: HashMap<String, Option<record::RecordState>> = HashMap::new();
        let mut child_ids: Vec<String> = self.children.keys().cloned().collect();
        child_ids.sort();

        for child_id in &child_ids {
            let Some(child) = self.children.get_mut(child_id) else {
                continue;
            };
            if let Some(dir) = workspaces_by_id.get(child_id).cloned() {
                events.extend(Self::maybe_announce_worktree(child, dir));
            }
            if let Some(file_state) = states_by_id.get(child_id) {
                child.alive_on_disk = file_state != "SUBAGENT_STATE_KILLED";
            }

            let model_before = child.tailer.model.clone();
            let mut child_events = child.tailer.poll();
            let db_state = record::record_state(&child.tailer.db_path);
            child_events.extend(child.tailer.reconcile_background_tasks(db_state.as_ref()));
            let model_changed = child.tailer.model != model_before;

            let owner_item_id = Some(child.tool_call_id.clone());
            let owner_cwd = child.cwd.clone();
            for binding in child.tailer.discovered_nested_spawns.drain(..) {
                nested_to_register.push((
                    binding.ack.conversation_id,
                    binding.spawn,
                    owner_item_id.clone(),
                    child_id.clone(),
                    owner_cwd.clone(),
                    binding.ack.workspace_dir,
                ));
            }

            let killed = !child.alive_on_disk;
            let db_active = db_state
                .as_ref()
                .is_some_and(record::RecordState::has_active_step);
            let reactivated = child.status != ItemStatus::InProgress
                && !killed
                && (child.tailer.saw_activity
                    || child.tailer.has_running_background_tasks()
                    || db_active);
            if reactivated {
                child.status = ItemStatus::InProgress;
                if !child.tailer.saw_activity {
                    // Reactivation from SQLite before the new transcript lines
                    // flush must clear any stale completion marker from the
                    // previous turn.
                    child.tailer.planner_yielded = false;
                }
                // Emit `ItemUpdated(InProgress)` before the new child events so
                // the mirror reopens its turn before recording them.
                events.push(AgentEvent::ItemUpdated(
                    child.snapshot(ItemStatus::InProgress, None),
                ));
            }

            events.extend(child_events);

            if model_changed && child.status == ItemStatus::InProgress && !reactivated {
                events.push(AgentEvent::ItemUpdated(
                    child.snapshot(ItemStatus::InProgress, None),
                ));
            }

            db_states.insert(child_id.clone(), db_state);
        }

        for (conv_id, spawn, owner_item_id, owner_conv, owner_cwd, workspace_dir) in
            nested_to_register
        {
            if !self.children.contains_key(&conv_id) {
                events.extend(self.register_child(
                    conv_id,
                    spawn,
                    owner_item_id,
                    owner_conv,
                    owner_cwd,
                    workspace_dir,
                ));
            }
        }

        // Compute which parent conversations still have an active nested child
        // before deciding terminal transitions.
        let active_nested_owners: HashSet<String> = self
            .children
            .values()
            .filter(|child| child.owner_item_id.is_some() && child.status == ItemStatus::InProgress)
            .map(|child| child.owner_conversation_id.clone())
            .collect();

        // Second pass: evaluate terminal transitions for `InProgress` children.
        for child_id in &child_ids {
            let has_active_nested = active_nested_owners.contains(child_id);
            let db_state = db_states.get(child_id).and_then(|s| s.as_ref());
            let Some(child) = self.children.get_mut(child_id) else {
                continue;
            };
            if child.status != ItemStatus::InProgress {
                continue;
            }

            let killed = !child.alive_on_disk;
            let has_running_work = child.tailer.has_running_background_tasks()
                || db_state.is_some_and(record::RecordState::has_active_step)
                || has_active_nested;

            if killed {
                events.extend(child.tailer.finish_open_tools_interrupted());
                child.status = ItemStatus::Interrupted;
                let summary = child.tailer.summary();
                events.push(AgentEvent::ItemCompleted(
                    child.snapshot(ItemStatus::Interrupted, summary),
                ));
            } else if child.tailer.planner_yielded && !has_running_work {
                child.status = ItemStatus::Completed;
                let summary = child.tailer.summary();
                events.push(AgentEvent::ItemCompleted(
                    child.snapshot(ItemStatus::Completed, summary),
                ));
            } else if !has_running_work
                && !child.tailer.last_error_transient
                && child.tailer.failed_in_db(db_state)
            {
                child.status = ItemStatus::Failed;
                let summary = child.tailer.failure_summary();
                events.push(AgentEvent::ItemCompleted(
                    child.snapshot(ItemStatus::Failed, summary),
                ));
            }
        }

        events
    }

    fn take_matching_spawn(&mut self, file: &SubagentFile) -> Option<SpawnedSubagent> {
        let role = file.subagent_descriptor.role.trim();
        let exact = self.unmatched_spawns.iter().position(|spawn| {
            spawn.agent_type == file.subagent_descriptor.type_name && spawn.description == role
        });
        let index = exact.or_else(|| {
            role.is_empty().then(|| {
                self.unmatched_spawns
                    .iter()
                    .position(|spawn| spawn.agent_type == file.subagent_descriptor.type_name)
            })?
        })?;
        self.unmatched_spawns.remove(index)
    }
}

fn read_subagent_files(state_dir: &Path, parent_session_id: &str) -> Vec<SubagentFile> {
    let dir = state_dir
        .join("brain")
        .join(parent_session_id)
        .join(".system_generated")
        .join("subagents");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<SubagentFile> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("json"))
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .filter_map(|text| serde_json::from_str::<SubagentFile>(&text).ok())
        .collect();
    files.sort_by(|a, b| {
        a.spawn_step_index
            .cmp(&b.spawn_step_index)
            .then_with(|| a.conversation_id.cmp(&b.conversation_id))
    });
    files
}

/// Dependencies for one Antigravity session's background subagent/proactive watcher.
pub(super) struct WatcherContext {
    pub(super) state_dir: PathBuf,
    pub(super) session_id: String,
    pub(super) parent_cwd: PathBuf,
    pub(super) acp_state: Arc<Mutex<State>>,
    pub(super) proactive: Arc<Mutex<ProactiveTracker>>,
    pub(super) mcp_servers: Arc<Mutex<Vec<String>>>,
    pub(super) events: Sender<AgentEvent>,
    pub(super) controls: Receiver<WatcherCommand>,
    pub(super) clock: crate::Clock,
}

/// The task that follows one Antigravity session's subagents and the turns
/// the agent starts on its own: idle until told of one, then reading their
/// records every [`POLL_INTERVAL`] of the host's clock while one runs.
///
/// It runs on the session's own connection, the thread its notifications are
/// handled on, so what it reports never overtakes what the agent sent before
/// it: the files are read off that thread, and the session's state is changed
/// and the events sent back on it with nothing awaited in between.
pub(super) async fn run_watcher(ctx: WatcherContext) {
    let WatcherContext {
        state_dir,
        session_id,
        parent_cwd,
        acp_state,
        proactive,
        mcp_servers,
        events,
        controls,
        clock,
    } = ctx;
    let mut watcher = {
        let (state_dir, session_id) = (state_dir.clone(), session_id.clone());
        crate::process::unblock(move || {
            WatcherState::with_mcp_servers(state_dir, session_id, parent_cwd, mcp_servers)
        })
        .await
    };
    let db_path = record::path(&state_dir, &session_id);
    let transcript_path = record::transcript_path(&state_dir, &session_id);

    let mut closing = false;
    loop {
        let (parent_turn_open, proactive_active) = {
            let state = acp_state.lock().unwrap_or_else(|held| held.into_inner());
            let tracker = proactive.lock().unwrap_or_else(|held| held.into_inner());
            (state.turn().is_some(), tracker.active.is_some())
        };
        let need_poll = watcher.has_active_subagents()
            || proactive_active
            || (parent_turn_open && watcher.has_alive_subagents());

        let next_command = if closing {
            None
        } else if need_poll {
            let due = clock.timer_at(clock.now() + POLL_INTERVAL);
            future::or(async { Some(controls.recv().await) }, async {
                due.await;
                None
            })
            .await
        } else {
            Some(controls.recv().await)
        };

        let mut immediate_events = Vec::new();
        let mut sync_seen = false;
        for cmd in next_command
            .into_iter()
            .chain(std::iter::from_fn(|| controls.try_recv().ok().map(Ok)))
        {
            match cmd {
                Ok(WatcherCommand::Spawned(spawn)) => watcher.on_spawn(spawn),
                Ok(WatcherCommand::SpawnBound { tool_call_id, ack }) => {
                    immediate_events.extend(watcher.on_spawn_bound(&tool_call_id, ack));
                }
                Ok(WatcherCommand::SpawnFailed(id)) => watcher.on_spawn_failed(&id),
                Ok(WatcherCommand::MessageSent { recipient, message }) => {
                    immediate_events.extend(watcher.on_message_sent(&recipient, message));
                }
                Ok(WatcherCommand::SyncSeen) => sync_seen = true,
                Ok(WatcherCommand::Wake) => {}
                Ok(WatcherCommand::Close) | Err(_) => {
                    closing = true;
                }
            }
        }

        let (context, proactive_check) = {
            let state = acp_state.lock().unwrap_or_else(|held| held.into_inner());
            let tracker = proactive.lock().unwrap_or_else(|held| held.into_inner());
            (
                state.usage(),
                tracker
                    .active
                    .as_ref()
                    .map(|active| (active.turn_id.clone(), active.since, active.usage_seen)),
            )
        };
        let (db, transcript) = (db_path.clone(), transcript_path.clone());
        let (polled_watcher, polled, ended, synced_step) = crate::process::unblock(move || {
            let polled = watcher.poll();
            let ended = proactive_check.and_then(|(turn_id, since, usage_seen)| {
                let end = if usage_seen {
                    record::proactive_turn_end(&db, &transcript, since, context)
                } else {
                    record::record_state(&db)
                        .filter(|state| !state.has_generating_step)
                        .and_then(|state| state.last)
                        .filter(|last| last.error && since.is_none_or(|seen| last.index > seen))
                        .map(|last| record::ProactiveEnd {
                            step_index: last.index,
                            status: TurnStatus::Failed,
                            usage: context,
                        })
                };
                end.map(|end| (turn_id, end))
            });
            let synced_step = sync_seen
                .then(|| record::last_step(&db).map(|step| step.index))
                .flatten();
            (watcher, polled, ended, synced_step)
        })
        .await;
        watcher = polled_watcher;

        // Back on the session's thread: nothing is awaited from here to the
        // last event sent. Lock `acp_state` before `proactive` consistently.
        let mut out = immediate_events;
        out.extend(polled);
        {
            let mut state = acp_state.lock().unwrap_or_else(|held| held.into_inner());
            let mut tracker = proactive.lock().unwrap_or_else(|held| held.into_inner());
            tracker.subagents_running = watcher.has_active_subagents();
            if let Some(step) = synced_step
                && tracker.seen.is_none_or(|seen| step > seen)
            {
                tracker.seen = Some(step);
            }
            if let Some((turn_id, end)) = ended
                && tracker
                    .active
                    .as_ref()
                    .is_some_and(|active| active.turn_id == turn_id)
            {
                tracker.active = None;
                if state.turn() == Some(turn_id.as_str()) {
                    tracker.seen = Some(end.step_index);
                    out.extend(tracker.background_open_tools(&state, &turn_id, end.status));
                    drop(tracker);
                    out.extend(state.end_turn(
                        &turn_id,
                        TurnEnd {
                            status: end.status,
                            message: None,
                            usage: end.usage,
                        },
                    ));
                }
            }
        }
        if closing {
            out.extend(watcher.finish_all_interrupted());
        }
        for event in out {
            // The session's event channel is unbounded: a send fails only
            // once its reader is gone.
            if events.try_send(event).is_err() {
                return;
            }
        }

        if closing {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("tcode-agy-subagent-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn write_subagent(
            &self,
            parent: &str,
            child: &str,
            type_name: &str,
            role: &str,
            state: &str,
            step: u64,
        ) {
            let dir = self
                .0
                .join("brain")
                .join(parent)
                .join(".system_generated")
                .join("subagents");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join(format!("{child}.json")),
                json!({
                    "conversationId": child,
                    "subagentDescriptor": { "typeName": type_name, "role": role },
                    "state": state,
                    "spawnStepIndex": step,
                })
                .to_string(),
            )
            .unwrap();
        }

        fn append_transcript(&self, child: &str, line: &Value) {
            let path = record::transcript_path(&self.0, child);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            use std::io::Write as _;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .unwrap();
            writeln!(file, "{line}").unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn parses_invoke_subagent_and_streams_child_transcript_to_completion() {
        let scratch = Scratch::new();
        let call: acp::ToolCall = serde_json::from_value(json!({
            "toolCallId": "call_sub_1",
            "title": "Run invoke_subagent",
            "kind": "other",
            "status": "in_progress",
            "rawInput": {
                "TypeName": "research",
                "Role": "Code Reader",
                "Prompt": "Read hello.txt and report back.",
                "Model": "inherit"
            }
        }))
        .unwrap();

        let spawn = parse_spawn(&call).expect("invoke_subagent should parse");
        assert_eq!(spawn.tool_call_id, "call_sub_1");
        assert_eq!(spawn.agent_type, "research");
        assert_eq!(spawn.description, "Code Reader");
        assert_eq!(spawn.model, None);

        let initial = spawn_events(&spawn);
        assert!(matches!(
            &initial[0],
            AgentEvent::ItemStarted(ThreadItem {
                id,
                parent_item_id: None,
                content: ItemContent::Subagent {
                    agent_type,
                    description,
                    status: ItemStatus::InProgress,
                    ..
                }
            }) if id == "call_sub_1" && agent_type == "research" && description == "Code Reader"
        ));
        assert!(matches!(
            &initial[1],
            AgentEvent::ItemCompleted(ThreadItem {
                parent_item_id: Some(parent),
                content: ItemContent::UserMessage { text, .. },
                ..
            }) if parent == "call_sub_1" && text == "Read hello.txt and report back."
        ));

        let mut watcher = WatcherState::new(scratch.0.clone(), "parent-1".into());
        watcher.on_spawn(spawn);
        scratch.write_subagent(
            "parent-1",
            "child-1",
            "research",
            "Code Reader",
            "SUBAGENT_STATE_ALIVE",
            3,
        );
        scratch.append_transcript(
            "child-1",
            &json!({
                "step_index": 0,
                "type": "SYSTEM_MESSAGE",
                "status": "DONE",
                "content": "internal preamble"
            }),
        );
        scratch.append_transcript(
            "child-1",
            &json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "model": "gemini-3.5-flash-lite",
                "thinking": "Inspecting the file",
                "tool_calls": [{
                    "name": "read_file",
                    "args": { "Path": "\"/repo/hello.txt\"" }
                }]
            }),
        );

        let first = watcher.poll();
        assert!(first.iter().any(|event| matches!(
            event,
            AgentEvent::ItemCompleted(ThreadItem {
                parent_item_id: Some(parent),
                content: ItemContent::Reasoning { text },
                ..
            }) if parent == "call_sub_1" && text == "Inspecting the file"
        )));
        assert!(first.iter().any(|event| matches!(
            event,
            AgentEvent::ItemStarted(ThreadItem {
                parent_item_id: Some(parent),
                content: ItemContent::ToolCall {
                    name,
                    input,
                    family: Some(family),
                    ..
                },
                ..
            }) if parent == "call_sub_1"
                && name == "read_file"
                && input == &json!({ "Path": "/repo/hello.txt" })
                && matches!(family.as_ref(), ToolFamily::Read { path, .. } if path == "/repo/hello.txt")
        )));
        assert!(first.iter().any(|event| matches!(
            event,
            AgentEvent::ItemUpdated(ThreadItem {
                id,
                parent_item_id: None,
                content: ItemContent::Subagent {
                    status: ItemStatus::InProgress,
                    model: Some(model),
                    ..
                },
            }) if id == "call_sub_1" && model == "gemini-3.5-flash-lite"
        )));

        scratch.append_transcript(
            "child-1",
            &json!({
                "step_index": 2,
                "type": "GENERIC",
                "status": "DONE",
                "content": "hello world"
            }),
        );
        scratch.append_transcript(
            "child-1",
            &json!({
                "step_index": 3,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "model": "gemini-3.5-flash-lite",
                "tool_calls": [{
                    "name": "send_message",
                    "args": {
                        "Recipient": "\"parent-1\"",
                        "Message": "\"The file says hello world\""
                    }
                }]
            }),
        );
        scratch.append_transcript(
            "child-1",
            &json!({
                "step_index": 4,
                "type": "GENERIC",
                "status": "DONE",
                "content": "Message sent"
            }),
        );
        scratch.append_transcript(
            "child-1",
            &json!({
                "step_index": 5,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "model": "gemini-3.5-flash-lite",
                "content": "Reported to parent."
            }),
        );

        let second = watcher.poll();
        assert!(matches!(
            second.last(),
            Some(AgentEvent::ItemCompleted(ThreadItem {
                id,
                parent_item_id: None,
                content: ItemContent::Subagent {
                    status: ItemStatus::Completed,
                    summary: Some(summary),
                    model: Some(model),
                    ..
                },
            })) if id == "call_sub_1"
                && summary == "The file says hello world"
                && model == "gemini-3.5-flash-lite"
        ));
        assert!(!watcher.has_active_subagents());
    }

    #[test]
    fn killed_subagent_reports_interrupted_and_preserves_parallel_correlation() {
        let scratch = Scratch::new();
        let mut watcher = WatcherState::new(scratch.0.clone(), "parent-2".into());
        watcher.on_spawn(SpawnedSubagent {
            tool_call_id: "call_a".into(),
            agent_type: "research".into(),
            description: "Reader A".into(),
            prompt: None,
            model: None,
        });
        watcher.on_spawn(SpawnedSubagent {
            tool_call_id: "call_b".into(),
            agent_type: "research".into(),
            description: "Reader B".into(),
            prompt: None,
            model: None,
        });

        scratch.write_subagent(
            "parent-2",
            "child-b",
            "research",
            "Reader B",
            "SUBAGENT_STATE_KILLED",
            4,
        );
        scratch.write_subagent(
            "parent-2",
            "child-a",
            "research",
            "Reader A",
            "SUBAGENT_STATE_ALIVE",
            4,
        );

        let events = watcher.poll();
        assert!(events.iter().any(|event| matches!(
            event,
            AgentEvent::ItemCompleted(ThreadItem {
                id,
                parent_item_id: None,
                content: ItemContent::Subagent {
                    status: ItemStatus::Interrupted,
                    description,
                    ..
                },
            }) if id == "call_b" && description == "Reader B"
        )));
        assert!(watcher.has_active_subagents());

        // Closing interrupts still-running subagents and clears pending work.
        let closing = watcher.finish_all_interrupted();
        assert!(matches!(
            closing.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem {
                id,
                parent_item_id: None,
                content: ItemContent::Subagent {
                    status: ItemStatus::Interrupted,
                    description,
                    ..
                },
            })] if id == "call_a" && description == "Reader A"
        ));
        assert!(!watcher.has_active_subagents());
    }

    #[test]
    fn failed_spawn_and_mismatched_type_do_not_cross_wire_or_wedge_watcher() {
        let scratch = Scratch::new();
        let mut watcher = WatcherState::new(scratch.0.clone(), "parent-3".into());
        watcher.on_spawn(SpawnedSubagent {
            tool_call_id: "call_explore".into(),
            agent_type: "explore".into(),
            description: "Task A".into(),
            prompt: None,
            model: None,
        });
        scratch.write_subagent(
            "parent-3",
            "child-other",
            "research",
            "Task A",
            "SUBAGENT_STATE_ALIVE",
            2,
        );
        // A different typeName must not grab `call_explore`.
        assert!(watcher.poll().is_empty());

        // A failed spawn is removed cleanly from `unmatched_spawns`.
        watcher.on_spawn_failed("call_explore");
        assert!(!watcher.has_active_subagents());

        // Even if an earlier child tool call had no `GENERIC` step, the final
        // `PLANNER_RESPONSE` drains it and settles the child.
        watcher.on_spawn(SpawnedSubagent {
            tool_call_id: "call_res".into(),
            agent_type: "research".into(),
            description: "Task A".into(),
            prompt: None,
            model: None,
        });
        scratch.append_transcript(
            "child-other",
            &json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "tool_calls": [{ "name": "read_file", "args": {} }]
            }),
        );
        scratch.append_transcript(
            "child-other",
            &json!({
                "step_index": 2,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "content": "Finished"
            }),
        );
        let events = watcher.poll();
        assert!(events.iter().any(|event| matches!(
            event,
            AgentEvent::ItemCompleted(ThreadItem {
                id,
                parent_item_id: None,
                content: ItemContent::Subagent {
                    status: ItemStatus::Completed,
                    summary: Some(summary),
                    ..
                },
            }) if id == "call_res" && summary == "Finished"
        )));
    }

    #[test]
    fn subagent_media_steps_populate_image_reads() {
        use base64::Engine as _;

        const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEElEQVR4nGNgYPiPAw0pCQCpcD/BFMrqcwAAAABJRU5ErkJggg==";
        let scratch = Scratch::new();
        let media_dir = scratch.0.join("media files");
        std::fs::create_dir_all(&media_dir).unwrap();
        let png_path = media_dir.join("step_1.png");
        let pdf_path = media_dir.join("step_1.pdf");
        std::fs::write(
            &png_path,
            base64::engine::general_purpose::STANDARD
                .decode(PNG_B64)
                .unwrap(),
        )
        .unwrap();
        std::fs::write(&pdf_path, b"%PDF-1.4\n").unwrap();
        let file_uri = |path: &Path| {
            let raw = path
                .to_string_lossy()
                .replace('\\', "/")
                .replace(' ', "%20");
            if raw.starts_with('/') {
                format!("file://{raw}")
            } else {
                format!("file:///{raw}")
            }
        };

        let mut watcher = WatcherState::new(scratch.0.clone(), "parent-img".into());
        watcher.on_spawn(SpawnedSubagent {
            tool_call_id: "call_img_sub".into(),
            agent_type: "research".into(),
            description: "Inspect screenshot".into(),
            prompt: None,
            model: None,
        });
        scratch.write_subagent(
            "parent-img",
            "child-img",
            "research",
            "Inspect screenshot",
            "SUBAGENT_STATE_ALIVE",
            1,
        );
        scratch.append_transcript(
            "child-img",
            &json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "tool_calls": [{
                    "name": "read_file",
                    "args": { "Path": serde_json::to_string(&png_path).unwrap() }
                }]
            }),
        );
        scratch.append_transcript(
            "child-img",
            &json!({
                "step_index": 2,
                "type": "GENERIC",
                "status": "DONE",
                "content": "Showing binary file of type image/png",
                "media": [
                    { "mime_type": "image/png", "uri": file_uri(&png_path) },
                    { "mime_type": "application/pdf", "uri": file_uri(&pdf_path) }
                ]
            }),
        );

        let events = watcher.poll();
        assert!(events.iter().any(|event| matches!(
            event,
            AgentEvent::ItemCompleted(ThreadItem {
                parent_item_id: Some(parent),
                content: ItemContent::ToolCall {
                    name,
                    image_reads,
                    ..
                },
                ..
            }) if parent == "call_img_sub"
                && name == "read_file"
                && image_reads.len() == 1
                && image_reads[0].media_type == "image/png"
                && image_reads[0].data_base64 == PNG_B64
        )));
    }

    /// A subagent that backgrounds a long command (`GENERIC` `status: "RUNNING"`)
    /// and yields its planner turn stays `InProgress` until the background task
    /// wakes it up and the child finishes its final turn; truncated `send_message`
    /// arguments still decode cleanly into the summary.
    #[test]
    fn background_task_keeps_subagent_in_progress_until_wakeup_finishes() {
        let scratch = Scratch::new();
        let mut watcher = WatcherState::new(scratch.0.clone(), "parent-bg".into());
        watcher.on_spawn(SpawnedSubagent {
            tool_call_id: "call_bg_sub".into(),
            agent_type: "worker".into(),
            description: "Run test suite".into(),
            prompt: None,
            model: None,
        });
        scratch.write_subagent(
            "parent-bg",
            "child-bg",
            "worker",
            "Run test suite",
            "SUBAGENT_STATE_ALIVE",
            1,
        );
        scratch.append_transcript(
            "child-bg",
            &json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "tool_calls": [{
                    "name": "run_command",
                    "args": { "CommandLine": "\"cargo test\"" }
                }]
            }),
        );
        scratch.append_transcript(
            "child-bg",
            &json!({
                "step_index": 2,
                "type": "GENERIC",
                "status": "RUNNING",
                "content": "Created At: 2026-12-05T20:57:59+08:00\nTool is running as a background task with task id: child-bg/task-2\nTask Description: cargo test"
            }),
        );
        scratch.append_transcript(
            "child-bg",
            &json!({
                "step_index": 3,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "content": "Waiting for cargo test to finish."
            }),
        );

        let first = watcher.poll();
        assert!(watcher.has_active_subagents());
        assert!(first.iter().any(|event| matches!(
            event,
            AgentEvent::ItemBackgrounded {
                item_id,
                parent_item_id: Some(parent),
            } if item_id == "child-bg:s1:t0" && parent == "call_bg_sub"
        )));
        assert!(
            !first.iter().any(|event| matches!(
                event,
                AgentEvent::ItemCompleted(ThreadItem { id, .. }) if id == "call_bg_sub"
            )),
            "yielding while a background command runs must not complete the subagent"
        );

        // Progress notice keeps both the background command and subagent open.
        scratch.append_transcript(
            "child-bg",
            &json!({
                "step_index": 4,
                "type": "SYSTEM_MESSAGE",
                "status": "DONE",
                "content": "<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-05T13:00:00Z sender=child-bg/task-2 priority=MESSAGE_PRIORITY_HIGH content=Background command is still running after 300s: cargo test\n</SYSTEM_MESSAGE>"
            }),
        );
        let progress = watcher.poll();
        assert!(watcher.has_active_subagents());
        assert!(!progress.iter().any(|event| matches!(
            event,
            AgentEvent::ItemCompleted(ThreadItem { id, .. })
                if id == "child-bg:s1:t0" || id == "call_bg_sub"
        )));

        // Task completion settles the command with its exit code, wakes the
        // subagent, and the final planner response completes the subagent with
        // the decoded (even if truncated) send_message summary.
        scratch.append_transcript(
            "child-bg",
            &json!({
                "step_index": 5,
                "type": "SYSTEM_MESSAGE",
                "status": "DONE",
                "content": "<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-05T13:01:00Z sender=child-bg/task-2 priority=MESSAGE_PRIORITY_HIGH content=Task id \"child-bg/task-2\" finished with result:\nDuration: 61s\nCommand exited with code 0.\n\nCommand output:\nall tests passed\n</SYSTEM_MESSAGE>"
            }),
        );
        scratch.append_transcript(
            "child-bg",
            &json!({
                "step_index": 6,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "tool_calls": [{
                    "name": "send_message",
                    "args": {
                        "Recipient": "\"parent-bg\"",
                        "Message": "\"All tests passed.\\nDetails: ok\n<truncated 120 bytes>"
                    }
                }]
            }),
        );
        scratch.append_transcript(
            "child-bg",
            &json!({
                "step_index": 7,
                "type": "GENERIC",
                "status": "DONE",
                "content": "Message sent"
            }),
        );
        scratch.append_transcript(
            "child-bg",
            &json!({
                "step_index": 8,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "content": "Reported to parent."
            }),
        );

        let second = watcher.poll();
        assert!(second.iter().any(|event| matches!(
            event,
            AgentEvent::ItemCompleted(ThreadItem {
                id,
                parent_item_id: Some(parent),
                content: ItemContent::CommandExecution {
                    exit_code: Some(0),
                    status: ItemStatus::Completed,
                    output,
                    ..
                },
            }) if id == "child-bg:s1:t0" && parent == "call_bg_sub" && output.contains("all tests passed")
        )));
        assert!(matches!(
            second.last(),
            Some(AgentEvent::ItemCompleted(ThreadItem {
                id,
                parent_item_id: None,
                content: ItemContent::Subagent {
                    status: ItemStatus::Completed,
                    summary: Some(summary),
                    ..
                },
            })) if id == "call_bg_sub"
                && summary == "All tests passed.\nDetails: ok\n<truncated 120 bytes>"
        ));
        assert!(!watcher.has_active_subagents());
    }

    /// `invoke_subagent`'s completion ack binds identical-role parallel spawns
    /// to their exact conversation ids, announces worktree `SessionMoved`, and
    /// nested `invoke_subagent` calls inside a child keep the child active
    /// until the grandchild completes.
    #[test]
    fn spawn_bound_binds_exact_child_id_announces_worktree_and_tracks_nested_subagent() {
        let scratch = Scratch::new();
        let mut watcher = WatcherState::new(scratch.0.clone(), "parent-nest".into());
        watcher.on_spawn(SpawnedSubagent {
            tool_call_id: "call_1".into(),
            agent_type: "worker".into(),
            description: "Same Role".into(),
            prompt: None,
            model: None,
        });
        watcher.on_spawn(SpawnedSubagent {
            tool_call_id: "call_2".into(),
            agent_type: "worker".into(),
            description: "Same Role".into(),
            prompt: None,
            model: None,
        });

        let worktree = scratch.0.join("wt-two");
        let worktree_uri = url::Url::from_file_path(&worktree).unwrap().to_string();
        let ack_text = format!(
            "Created the following subagent:\n{}\nThe subagent will send you a message.",
            json!({"conversationId": "child-two", "workspaceUris": [worktree_uri]})
        );
        let ack = parse_spawn_ack(None, Some(&Value::String(ack_text))).unwrap();
        let bound = watcher.on_spawn_bound("call_2", ack);
        assert!(matches!(
            bound.as_slice(),
            [AgentEvent::SessionMoved {
                from,
                to,
                parent_item_id: Some(parent),
            }] if from == Path::new("/repo") && *to == worktree && parent == "call_2"
        ));

        // Child spawns a grandchild and yields waiting for it.
        scratch.append_transcript(
            "child-two",
            &json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "tool_calls": [{
                    "name": "invoke_subagent",
                    "args": {
                        "TypeName": "\"research\"",
                        "Role": "\"Deep Check\"",
                        "Prompt": "\"Inspect schema\""
                    }
                }]
            }),
        );
        scratch.append_transcript(
            "child-two",
            &json!({
                "step_index": 2,
                "type": "GENERIC",
                "status": "DONE",
                "content": format!(
                    "Created the following subagent:\n{}",
                    json!({"conversationId": "grandchild-1", "workspaceUris": [worktree_uri]})
                )
            }),
        );
        scratch.append_transcript(
            "child-two",
            &json!({
                "step_index": 3,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "content": "Waiting on Deep Check."
            }),
        );

        let first = watcher.poll();
        assert!(first.iter().any(|event| matches!(
            event,
            AgentEvent::ItemStarted(ThreadItem {
                id,
                parent_item_id: Some(parent),
                content: ItemContent::Subagent {
                    agent_type,
                    description,
                    status: ItemStatus::InProgress,
                    ..
                },
            }) if id == "child-two:s1:t0"
                && parent == "call_2"
                && agent_type == "research"
                && description == "Deep Check"
        )));
        assert!(
            !first.iter().any(|event| matches!(
                event,
                AgentEvent::ItemCompleted(ThreadItem { id, .. }) if id == "call_2"
            )),
            "child must stay InProgress while its grandchild runs"
        );

        // Once the grandchild finishes and wakes the child, both settle in order.
        scratch.append_transcript(
            "grandchild-1",
            &json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "content": "Schema looks good."
            }),
        );
        let second = watcher.poll();
        assert!(second.iter().any(|event| matches!(
            event,
            AgentEvent::ItemCompleted(ThreadItem {
                id,
                parent_item_id: Some(parent),
                content: ItemContent::Subagent {
                    status: ItemStatus::Completed,
                    summary: Some(summary),
                    ..
                },
            }) if id == "child-two:s1:t0" && parent == "call_2" && summary == "Schema looks good."
        )));
        let third = watcher.poll();
        assert!(third.iter().any(|event| matches!(
            event,
            AgentEvent::ItemCompleted(ThreadItem {
                id,
                parent_item_id: None,
                content: ItemContent::Subagent {
                    status: ItemStatus::Completed,
                    ..
                },
            }) if id == "call_2"
        )));
    }

    /// Failed tool steps report `ItemStatus::Failed`, transient retry errors
    /// do not fail the subagent, and a child that failed on an API error
    /// reactivates cleanly (reopening its mirror before emitting new items)
    /// once Antigravity retries and succeeds.
    #[test]
    fn tool_error_transient_retry_and_reactivation_update_subagent_state() {
        let scratch = Scratch::new();
        let mut watcher = WatcherState::new(scratch.0.clone(), "parent-err".into());
        watcher.on_spawn(SpawnedSubagent {
            tool_call_id: "call_err".into(),
            agent_type: "worker".into(),
            description: "Resilient Worker".into(),
            prompt: None,
            model: None,
        });
        scratch.write_subagent(
            "parent-err",
            "child-err",
            "worker",
            "Resilient Worker",
            "SUBAGENT_STATE_ALIVE",
            1,
        );
        let write_db = |rows: &[(i64, i64, i64)]| {
            let db = record::path(&scratch.0, "child-err");
            std::fs::create_dir_all(db.parent().unwrap()).unwrap();
            let _ = std::fs::remove_file(&db);
            smol::future::block_on(async {
                let database = turso::Builder::new_local(&db.to_string_lossy())
                    .build()
                    .await
                    .unwrap();
                let conn = database.connect().unwrap();
                conn.execute(
                    "CREATE TABLE steps (idx integer, step_type integer NOT NULL DEFAULT 0, status integer NOT NULL DEFAULT 3, PRIMARY KEY (idx))",
                    (),
                )
                .await
                .unwrap();
                for &(idx, step_type, status) in rows {
                    conn.execute(
                        "INSERT INTO steps (idx, step_type, status) VALUES (?, ?, ?)",
                        (idx, step_type, status),
                    )
                    .await
                    .unwrap();
                }
            });
        };

        // Tool call fails (`GENERIC` `ERROR`) + transient malformed-call retry.
        scratch.append_transcript(
            "child-err",
            &json!({
                "step_index": 1,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "tool_calls": [{ "name": "read_file", "args": { "Path": "\"/missing\"" } }]
            }),
        );
        scratch.append_transcript(
            "child-err",
            &json!({
                "step_index": 2,
                "type": "GENERIC",
                "status": "ERROR",
                "content": "file does not exist"
            }),
        );
        scratch.append_transcript(
            "child-err",
            &json!({
                "step_index": 3,
                "type": "ERROR_MESSAGE",
                "status": "DONE",
                "error": "A response attempt was discarded because it contained an improperly formatted function call"
            }),
        );
        write_db(&[(1, 15, 3), (2, 132, 7), (3, 17, 3)]);

        let first = watcher.poll();
        assert!(first.iter().any(|event| matches!(
            event,
            AgentEvent::ItemCompleted(ThreadItem {
                id,
                parent_item_id: Some(parent),
                content: ItemContent::ToolCall {
                    status: ItemStatus::Failed,
                    output: Some(output),
                    ..
                },
            }) if id == "child-err:s1:t0" && parent == "call_err" && output == "file does not exist"
        )));
        assert!(
            watcher.has_active_subagents(),
            "transient discarded response error must not mark the subagent failed"
        );

        // An API error step with no active generation marks the subagent Failed
        // with the real error message.
        scratch.append_transcript(
            "child-err",
            &json!({
                "step_index": 4,
                "type": "ERROR_MESSAGE",
                "status": "DONE",
                "error": "API error (attempt 1): TLS handshake timeout"
            }),
        );
        write_db(&[(1, 15, 3), (2, 132, 7), (3, 17, 3), (4, 17, 3)]);
        let failed = watcher.poll();
        assert!(failed.iter().any(|event| matches!(
            event,
            AgentEvent::ItemCompleted(ThreadItem {
                id,
                content: ItemContent::Subagent {
                    status: ItemStatus::Failed,
                    summary: Some(summary),
                    ..
                },
                ..
            }) if id == "call_err" && summary.contains("TLS handshake timeout")
        )));
        assert!(!watcher.has_active_subagents());

        // When the retry later succeeds, the subagent reopens (`ItemUpdated(InProgress)`)
        // before emitting the recovered message and finally settles `Completed`.
        scratch.append_transcript(
            "child-err",
            &json!({
                "step_index": 5,
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "content": "Recovered and finished."
            }),
        );
        write_db(&[(1, 15, 3), (2, 132, 7), (3, 17, 3), (4, 17, 3), (5, 15, 3)]);
        let recovered = watcher.poll();
        let reopen_pos = recovered
            .iter()
            .position(|event| {
                matches!(
                    event,
                    AgentEvent::ItemUpdated(ThreadItem {
                        id,
                        content: ItemContent::Subagent {
                            status: ItemStatus::InProgress,
                            ..
                        },
                        ..
                    }) if id == "call_err"
                )
            })
            .expect("subagent should reopen on retry recovery");
        let msg_pos = recovered
            .iter()
            .position(|event| {
                matches!(
                    event,
                    AgentEvent::ItemCompleted(ThreadItem {
                        parent_item_id: Some(parent),
                        content: ItemContent::AssistantMessage { text, .. },
                        ..
                    }) if parent == "call_err" && text == "Recovered and finished."
                )
            })
            .expect("recovered message should be emitted");
        let done_pos = recovered
            .iter()
            .position(|event| {
                matches!(
                    event,
                    AgentEvent::ItemCompleted(ThreadItem {
                        id,
                        content: ItemContent::Subagent {
                            status: ItemStatus::Completed,
                            summary: Some(summary),
                            ..
                        },
                        ..
                    }) if id == "call_err" && summary == "Recovered and finished."
                )
            })
            .expect("subagent should settle completed after recovery");
        assert!(reopen_pos < msg_pos && msg_pos < done_pos);
    }
}

use crate::JsonValueExt as _;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::claude::{ToolItem, is_agent_tool, is_handback_note, spawned_subagent};
use crate::process::JsonlTailer;
use crate::{AgentEvent, ItemContent, ItemStatus, ThreadItem};

enum ChildTool {
    Call(ToolItem),
    Subagent {
        content: ItemContent,
        background: bool,
    },
}

pub(crate) struct TranscriptMapper {
    parent_id: String,
    tools: HashMap<String, ChildTool>,
    next_user_id: u64,
    model: Option<(Option<String>, Option<String>)>,
}

impl TranscriptMapper {
    pub(crate) fn new(parent_id: impl Into<String>) -> Self {
        Self {
            parent_id: parent_id.into(),
            tools: HashMap::new(),
            next_user_id: 0,
            model: None,
        }
    }

    pub(crate) fn map_value(&mut self, value: &Value) -> Vec<AgentEvent> {
        if should_skip(value) {
            return Vec::new();
        }
        if let Some(seen) = model_and_effort(value) {
            self.model = Some(seen);
        }
        match value.str_at("type") {
            Some("assistant") => self.map_assistant(value),
            Some("user") => self.map_user(value),
            _ => Vec::new(),
        }
    }

    fn map_assistant(&mut self, value: &Value) -> Vec<AgentEvent> {
        let Some(blocks) = value.arr_ptr("/message/content") else {
            return Vec::new();
        };
        let message_id = value
            .pointer("/message/id")
            .or_else(|| value.get("uuid"))
            .and_then(Value::as_str)
            .unwrap_or("assistant");
        let mut events = Vec::new();
        for (index, block) in blocks.iter().enumerate() {
            match block.str_at("type") {
                Some("text") => {
                    let text = block.str_at("text").unwrap_or_default();
                    if !text.is_empty() {
                        events.push(AgentEvent::ItemCompleted(self.item(
                            format!("{message_id}:{index}"),
                            ItemContent::AssistantMessage {
                                text: text.into(),
                                summarized: false,
                            },
                        )));
                    }
                }
                Some("thinking") => {
                    let text = block
                        .get("thinking")
                        .or_else(|| block.get("text"))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if !text.is_empty() {
                        events.push(AgentEvent::ItemCompleted(self.item(
                            format!("{message_id}:{index}"),
                            ItemContent::Reasoning { text: text.into() },
                        )));
                    }
                }
                Some("tool_use") => {
                    let Some(id) = block.str_at("id").filter(|id| *id != self.parent_id) else {
                        continue;
                    };
                    let name = block.str_at("name").unwrap_or("tool").to_owned();
                    let input = block.get("input").cloned().unwrap_or(Value::Null);
                    if is_agent_tool(&name.to_lowercase()) {
                        let content = spawned_subagent(&input);
                        let background = input.bool_at("run_in_background").unwrap_or(false);
                        self.tools.insert(
                            id.to_owned(),
                            ChildTool::Subagent {
                                content: content.clone(),
                                background,
                            },
                        );
                        events.push(AgentEvent::ItemStarted(self.nested_subagent(id, content)));
                        continue;
                    }
                    let (call, content) = ToolItem::started(name, input);
                    self.tools.insert(id.to_owned(), ChildTool::Call(call));
                    events.push(AgentEvent::ItemStarted(self.item(id, content)));
                }
                _ => {}
            }
        }
        events
    }

    fn map_user(&mut self, value: &Value) -> Vec<AgentEvent> {
        let Some(content) = value.pointer("/message/content") else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for block in crate::claude::content_blocks(content) {
            match block {
                crate::claude::UserBlock::Text(text) => {
                    if is_user_noise(text) || crate::claude::is_interruption_marker(text) {
                        continue;
                    }
                    self.next_user_id += 1;
                    events.push(AgentEvent::ItemCompleted(self.item(
                        format!("user-{}", self.next_user_id),
                        ItemContent::UserMessage {
                            text: text.into(),
                            attachments: Vec::new(),
                        },
                    )));
                }
                crate::claude::UserBlock::ToolResult { id, block } => {
                    let Some(tool) = (!id.is_empty()).then(|| self.tools.remove(id)).flatten()
                    else {
                        continue;
                    };
                    match tool {
                        ChildTool::Call(call) => {
                            let result = value
                                .get("tool_use_result")
                                .or_else(|| value.get("toolUseResult"));
                            events.push(AgentEvent::ItemCompleted(
                                self.item(id, call.finished(block, result)),
                            ));
                        }
                        ChildTool::Subagent {
                            content,
                            background,
                        } => {
                            let failed = block.bool_at("is_error").unwrap_or(false);
                            let output = content_text(block.get("content"));
                            let status = if failed {
                                ItemStatus::Failed
                            } else {
                                ItemStatus::Completed
                            };
                            if background || launch_acknowledged(value, &output) {
                                continue;
                            }
                            let ItemContent::Subagent {
                                agent_type,
                                description,
                                model,
                                effort,
                                ..
                            } = content
                            else {
                                continue;
                            };
                            let summary = (!output.trim().is_empty() && !is_handback_note(&output))
                                .then_some(output);
                            events.push(AgentEvent::ItemCompleted(self.nested_subagent(
                                id,
                                ItemContent::Subagent {
                                    agent_type,
                                    description,
                                    status,
                                    summary,
                                    model,
                                    effort,
                                    in_run: None,
                                },
                            )));
                        }
                    }
                }
            }
        }
        events
    }

    fn item(&self, raw_id: impl std::fmt::Display, content: ItemContent) -> ThreadItem {
        ThreadItem::child(
            format!("{}:{raw_id}", self.parent_id),
            Some(self.parent_id.clone()),
            content,
        )
    }

    fn nested_subagent(&self, tool_use_id: &str, content: ItemContent) -> ThreadItem {
        ThreadItem::child(tool_use_id, Some(self.parent_id.clone()), content)
    }
}

fn launch_acknowledged(value: &Value, output: &str) -> bool {
    ["/tool_use_result/status", "/toolUseResult/status"]
        .iter()
        .any(|pointer| value.pointer(pointer).and_then(Value::as_str) == Some("async_launched"))
        || output.starts_with("Async agent launched successfully")
}

pub(crate) struct TailReader {
    tail: JsonlTailer,
    previous: Vec<JsonlTailer>,
    mapper: TranscriptMapper,
}

impl TailReader {
    pub(crate) fn new(path: PathBuf, parent_id: impl Into<String>, user_rows: u64) -> Self {
        let mut mapper = TranscriptMapper::new(parent_id);
        mapper.next_user_id = user_rows;
        Self {
            tail: JsonlTailer::new(path),
            previous: Vec::new(),
            mapper,
        }
    }

    pub(crate) fn follow(&mut self, path: PathBuf) {
        let previous = std::mem::replace(&mut self.tail, JsonlTailer::new(path));
        self.previous.push(previous);
    }

    pub(crate) fn retire_previous(&mut self) {
        self.previous.clear();
    }

    pub(crate) fn user_rows(&self) -> u64 {
        self.mapper.next_user_id
    }

    pub(crate) fn take_model(&mut self) -> Option<(Option<String>, Option<String>)> {
        self.mapper.model.take()
    }

    pub(crate) fn read_appended(&mut self) -> std::io::Result<Vec<AgentEvent>> {
        let Self {
            tail,
            previous,
            mapper,
        } = self;
        let mut events = Vec::new();
        for tail in previous.iter_mut().chain([tail]) {
            match tail.read_json::<Value>(|value| events.extend(mapper.map_value(&value))) {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                result => result?,
            }
        }
        Ok(events)
    }
}

pub(crate) fn read_subagent_spawn(
    claude_dir: &Path,
    session_id: &str,
    task_id: &str,
) -> Option<ThreadItem> {
    let session_dir = find_named_dir(&claude_dir.join("projects"), session_id, 5)?;
    let name = format!("agent-{task_id}.meta.json");
    let path = subagent_metas(&session_dir)
        .into_iter()
        .find(|path| path.file_name().is_some_and(|file| file == name.as_str()))?;
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    Some(ThreadItem::new(
        meta.get("toolUseId")?.as_str()?,
        ItemContent::Subagent {
            agent_type: meta.get("agentType")?.as_str()?.to_owned(),
            description: meta.get("description")?.as_str()?.to_owned(),
            status: ItemStatus::Completed,
            summary: None,
            model: None,
            effort: None,
            in_run: None,
        },
    ))
}

pub(crate) fn find_transcript(
    claude_dir: &Path,
    session_id: &str,
    task_id: &str,
    tool_use_id: &str,
) -> Option<PathBuf> {
    let session_dir = find_named_dir(&claude_dir.join("projects"), session_id, 5)?;
    let task_path = session_dir.join("tasks").join(format!("{task_id}.output"));
    if task_path.is_file() {
        return Some(task_path);
    }
    for path in subagent_metas(&session_dir) {
        let Ok(meta) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(meta) = serde_json::from_str::<Value>(&meta) else {
            continue;
        };
        if meta.str_at("toolUseId") == Some(tool_use_id) {
            let transcript = path.with_file_name(
                path.file_name()
                    .and_then(|name| name.to_str())?
                    .trim_end_matches(".meta.json")
                    .to_owned()
                    + ".jsonl",
            );
            return transcript.is_file().then_some(transcript);
        }
    }
    None
}

fn subagent_metas(session_dir: &Path) -> Vec<PathBuf> {
    fn visit(dir: &Path, metas: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                visit(&path, metas);
            } else if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".meta.json"))
            {
                metas.push(path);
            }
        }
    }
    let mut metas = Vec::new();
    visit(&session_dir.join("subagents"), &mut metas);
    metas
}

fn find_named_dir(root: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if path.file_name().and_then(|part| part.to_str()) == Some(name) {
            return Some(path);
        }
        if let Some(found) = find_named_dir(&path, name, depth - 1) {
            return Some(found);
        }
    }
    None
}

pub(crate) fn model_and_effort(value: &Value) -> Option<(Option<String>, Option<String>)> {
    if value.str_at("type") != Some("assistant") {
        return None;
    }
    let text = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let model = text(value.pointer("/message/model")).filter(|model| model != "<synthetic>");
    let effort = text(value.get("effort"));
    (model.is_some() || effort.is_some()).then_some((model, effort))
}

fn should_skip(value: &Value) -> bool {
    matches!(
        value.str_at("type"),
        Some("queue-operation" | "summary" | "file-history-snapshot")
    ) || value.get("attachment").is_some()
        || value.flag("isMeta")
        || value.flag("isSynthetic")
}

fn is_user_noise(text: &str) -> bool {
    let text = text.trim_start();
    [
        "<command-message>",
        "<command-name>",
        "<local-command-stdout>",
        "Caveat: The messages below",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
}

fn content_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|block| block.str_at("text"))
            .collect::<Vec<_>>()
            .join("\n"),
        Some(value) => value.to_string(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::Write;

    use super::*;

    #[test]
    fn tail_reader_maps_only_new_complete_lines() {
        let path = std::env::temp_dir().join(format!(
            "tcode-subagent-tail-{}-{}.jsonl",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut file = File::create(&path).unwrap();
        writeln!(file, r#"{{"type":"user","message":{{"content":"do it"}}}}"#).unwrap();
        file.flush().unwrap();

        let mut tail = TailReader::new(path.clone(), "spawn-1", 0);
        let first = tail.read_appended().unwrap();
        assert_eq!(first.len(), 1);
        assert!(matches!(
            &first[0],
            AgentEvent::ItemCompleted(ThreadItem { parent_item_id: Some(parent), content: ItemContent::UserMessage { text, .. }, .. })
                if parent == "spawn-1" && text == "do it"
        ));

        write!(file, r#"{{"type":"assistant","message":{{"id":"m1","content":[{{"type":"text","text":"working"}}]}}}}"#).unwrap();
        file.flush().unwrap();
        assert!(
            tail.read_appended().unwrap().is_empty(),
            "partial record must wait for LF"
        );
        writeln!(file).unwrap();
        file.flush().unwrap();
        let second = tail.read_appended().unwrap();
        assert_eq!(second.len(), 1);
        assert!(matches!(
            &second[0],
            AgentEvent::ItemCompleted(ThreadItem { id, content: ItemContent::AssistantMessage { text, .. }, .. })
                if id == "spawn-1:m1:0" && text == "working"
        ));
        assert!(tail.read_appended().unwrap().is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_fork_transcript_does_not_make_its_own_spawn_a_nested_subagent() {
        let mut mapper = TranscriptMapper::new("toolu_fork");
        let lines = [
            r#"{"type":"assistant","isSidechain":true,"message":{"id":"m0","content":[{"type":"tool_use","id":"toolu_fork","name":"Agent","input":{"subagent_type":"fork","description":"Inherited spawn","prompt":"go"}}]}}"#,
            r#"{"type":"user","isSidechain":true,"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_fork","content":"forked"}]}}"#,
            r#"{"type":"assistant","isSidechain":true,"message":{"id":"m1","content":[{"type":"tool_use","id":"toolu_nested","name":"Agent","input":{"subagent_type":"general-purpose","description":"Nested","prompt":"look"}}]}}"#,
        ];
        let events: Vec<_> = lines
            .iter()
            .flat_map(|line| mapper.map_value(&serde_json::from_str(line).unwrap()))
            .collect();

        let subagents: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                AgentEvent::ItemStarted(item) | AgentEvent::ItemCompleted(item)
                    if matches!(item.content, ItemContent::Subagent { .. }) =>
                {
                    Some((item.id.as_str(), item.parent_item_id.as_deref()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(subagents, [("toolu_nested", Some("toolu_fork"))]);
    }

    #[test]
    fn a_transcript_in_a_subagents_subdirectory_is_found() {
        let claude_dir =
            std::env::temp_dir().join(format!("tcode-subagent-dirs-{}", uuid::Uuid::new_v4()));
        let run =
            claude_dir.join("projects/-work-example/session-1/subagents/workflows/wf_example1");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(
            run.join("agent-a1.meta.json"),
            r#"{"agentType":"general-purpose","description":"Check the build","toolUseId":"toolu_wf"}"#,
        )
        .unwrap();
        std::fs::write(run.join("agent-a1.jsonl"), "").unwrap();
        assert_eq!(
            find_transcript(&claude_dir, "session-1", "a1", "toolu_wf"),
            Some(run.join("agent-a1.jsonl"))
        );
        assert!(matches!(
            read_subagent_spawn(&claude_dir, "session-1", "a1"),
            Some(ThreadItem { id, .. }) if id == "toolu_wf"
        ));
        let _ = std::fs::remove_dir_all(claude_dir);
    }

    #[test]
    fn image_read_shows_the_image_and_not_the_synthetic_scale_note() {
        let mut mapper = TranscriptMapper::new("spawn-1");
        mapper.map_value(&serde_json::json!({"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"read","name":"Read","input":{"file_path":"/tmp/shot.png"}}]}}));
        let completed = mapper.map_value(&serde_json::json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"read","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AQID"}}]}]}}));
        assert!(
            matches!(
                &completed[..],
                [AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::ToolCall { image_reads, .. }, .. })]
                    if image_reads.len() == 1 && image_reads[0].media_type == "image/png"
            ),
            "{completed:?}"
        );
        let note = mapper.map_value(&serde_json::json!({"type":"user","isSynthetic":true,"message":{"content":[{"type":"text","text":"[Image: original 2400x1602, displayed at 2000x1335. Multiply coordinates by 1.20 to map to original image.]"}]}}));
        assert!(note.is_empty(), "{note:?}");
    }
}

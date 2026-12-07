use std::io;

use agent::{ItemContent, PlanStepStatus};
use serde::Serialize;
use tcode_core::project::SessionMeta;
use tcode_core::relay::render_relay_transcript;
use tcode_core::session::{EntryContent, Timeline};
use tcode_protocol::ThreadExportFormat;

use crate::store::SessionStore;

const EXPORT_VERSION: u32 = 1;

#[derive(Debug, Serialize)]
struct TcodeThreadHeader {
    #[serde(rename = "type")]
    kind: String,
    version: u32,
    meta: SessionMeta,
    attachments: String,
    redaction: String,
}

pub fn render_thread(
    store: &SessionStore,
    meta: &SessionMeta,
    format: ThreadExportFormat,
) -> io::Result<Vec<u8>> {
    match format {
        ThreadExportFormat::Jsonl => render_jsonl(meta, &store.read_event_log(&meta.id)?),
        ThreadExportFormat::Markdown => {
            let events = store.read_events(&meta.id)?;
            Ok(render_markdown(meta, &Timeline::fold_events(events)).into_bytes())
        }
    }
}

pub fn export_mime(format: ThreadExportFormat) -> &'static str {
    match format {
        ThreadExportFormat::Jsonl => "application/x-ndjson",
        ThreadExportFormat::Markdown => "text/markdown",
    }
}

pub fn export_file_name(title: &str, format: ThreadExportFormat) -> String {
    let extension = match format {
        ThreadExportFormat::Jsonl => "jsonl",
        ThreadExportFormat::Markdown => "md",
    };
    let sanitized: String = title
        .chars()
        .map(|character| match character {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            character if character.is_control() => '-',
            character => character,
        })
        .collect();
    let sanitized = sanitized.trim().trim_matches('.');
    let stem: String = if sanitized.is_empty() {
        "thread".into()
    } else {
        sanitized.chars().take(120).collect()
    };
    format!("{stem}.{extension}")
}

fn render_jsonl(meta: &SessionMeta, event_log: &[u8]) -> io::Result<Vec<u8>> {
    let header = TcodeThreadHeader {
        kind: "tcode_thread".into(),
        version: EXPORT_VERSION,
        meta: meta.clone(),
        attachments: "references_only".into(),
        redaction: "none".into(),
    };
    let mut output = serde_json::to_vec(&header).map_err(invalid_data)?;
    output.push(b'\n');
    output.extend_from_slice(event_log);
    if !event_log.is_empty() && !event_log.ends_with(b"\n") {
        output.push(b'\n');
    }
    Ok(output)
}

pub fn render_markdown(meta: &SessionMeta, timeline: &Timeline) -> String {
    let model = meta.model.as_deref().unwrap_or("provider default");
    let mut output = format!(
        "# {}\n\n- Format: Tcode Markdown export v1\n- Session ID: `{}`\n- Provider/model: {} / {}\n- Workspace: `{}`\n- Created: {} (Unix seconds)\n- Updated: {} (Unix seconds)\n- Attachments: referenced by recorded local path; file bytes are not embedded.\n- Privacy: no automatic redaction; recorded messages and tool summaries may contain sensitive data. Provider secrets and settings are not included.\n\n",
        meta.title,
        meta.id,
        meta.provider.display_name(),
        model,
        meta.cwd.display(),
        meta.created_at,
        meta.updated_at,
    );
    let transcript = render_relay_transcript(
        timeline,
        &meta.cwd,
        meta.provider,
        meta.model.as_deref(),
        usize::MAX,
    );
    if transcript.is_empty() {
        output.push_str("## Conversation\n\n_No completed turns._\n\n");
        render_incomplete_timeline(&mut output, timeline);
    } else {
        output.push_str(&transcript.replacen("# Conversation relay", "## Conversation", 1));
    }

    let attachments = attachment_references(timeline);
    if !attachments.is_empty() {
        output.push_str("\n## Attachment references\n\n");
        for path in attachments {
            output.push_str("- `");
            output.push_str(&path.replace('`', "\\`"));
            output.push_str("`\n");
        }
    }
    if !output.ends_with('\n') {
        output.push('\n');
    }
    output
}

fn render_incomplete_timeline(output: &mut String, timeline: &Timeline) {
    for turn in 0..timeline.turns.len() {
        output.push_str(&format!("### Turn {} (incomplete)\n\n", turn + 1));
        for entry in timeline.entries.iter().filter(|entry| entry.turn == turn) {
            match &entry.content {
                EntryContent::Item(ItemContent::UserMessage { text, .. })
                | EntryContent::Steer { text, .. } => {
                    output.push_str("#### User\n\n");
                    output.push_str(text);
                    output.push_str("\n\n");
                }
                EntryContent::Feedback { text } => {
                    output.push_str("#### User\n\n");
                    output.push_str(text);
                    output.push_str("\n\n");
                }
                EntryContent::Item(ItemContent::AssistantMessage { text, .. }) => {
                    output.push_str("#### Assistant\n\n");
                    output.push_str(text);
                    output.push_str("\n\n");
                }
                EntryContent::Item(ItemContent::Plan { markdown }) => {
                    output.push_str("#### Plan\n\n");
                    output.push_str(markdown);
                    output.push_str("\n\n");
                }
                EntryContent::Item(ItemContent::PlanModeEntered { reason }) => {
                    output.push_str("#### Entered plan mode\n\n");
                    if let Some(reason) = reason {
                        output.push_str(reason);
                        output.push_str("\n\n");
                    }
                }
                EntryContent::Item(ItemContent::Reasoning { .. }) => {}
                activity => output.push_str(&format!("- Activity: `{activity:?}`\n")),
            }
        }
        output.push('\n');
    }
    if !timeline.plan_steps.is_empty() {
        output.push_str("### Current todo state\n\n");
        if let Some(explanation) = timeline.plan_explanation.as_deref() {
            output.push_str(explanation);
            output.push_str("\n\n");
        }
        for step in &timeline.plan_steps {
            let (marker, suffix) = match step.status {
                PlanStepStatus::Completed => ("x", ""),
                PlanStepStatus::InProgress => (" ", " (in progress)"),
                PlanStepStatus::Pending => (" ", ""),
            };
            output.push_str(&format!("- [{marker}] {}{suffix}\n", step.step));
        }
    }
}

fn attachment_references(timeline: &Timeline) -> Vec<String> {
    let mut paths = Vec::new();
    for entry in &timeline.entries {
        match &entry.content {
            EntryContent::Item(ItemContent::UserMessage { attachments, .. })
            | EntryContent::Steer { attachments, .. } => paths.extend(attachments.iter().cloned()),
            _ => {}
        }
    }
    paths
}

fn invalid_data(error: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use agent::test_support::{ev, item};
    use agent::{AgentEvent, ItemContent, ItemStatus, PlanStep, PlanStepStatus, ProviderKind};

    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(label: &str) -> Self {
            Self(
                std::env::temp_dir().join(format!("tcode-export-{label}-{}", uuid::Uuid::new_v4())),
            )
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fixture(store: &SessionStore) -> SessionMeta {
        let mut meta = SessionMeta::new(
            ProviderKind::ClaudeCode,
            PathBuf::from("/work/project"),
            Some("opus".into()),
        );
        meta.id = "session-export-1".into();
        meta.title = "Export fixture".into();
        (meta.created_at, meta.updated_at) = (100, 200);
        let events = [
            ev::completed(agent::ThreadItem::new(
                "user-1",
                ItemContent::UserMessage {
                    text: "Inspect the project".into(),
                    attachments: vec!["/work/project/screenshot.png".into()],
                },
            )),
            ev::turn_started("turn-1"),
            ev::completed(item::tool(
                "tool-1",
                "read_file",
                serde_json::json!({"path": "src/main.rs"}),
                Some("read 12 lines"),
                ItemStatus::Completed,
            )),
            AgentEvent::PlanUpdated {
                turn_id: Some("turn-1".into()),
                explanation: Some("Implementation order".into()),
                steps: vec![
                    PlanStep {
                        step: "Inspect".into(),
                        status: PlanStepStatus::Completed,
                    },
                    PlanStep {
                        step: "Implement".into(),
                        status: PlanStepStatus::InProgress,
                    },
                ],
            },
            ev::assistant("assistant-1", "The project is ready."),
            ev::turn_done("turn-1"),
        ];
        for (i, event) in events.iter().enumerate() {
            store
                .append_event(&meta.id, 1_000 + i as u64, event)
                .unwrap();
        }
        store.upsert_meta(&meta).unwrap();
        meta
    }

    #[test]
    fn rows_of_types_no_build_writes_any_more_read_as_stored_and_export() {
        let dir = Dir::new("legacy-plan");
        fs::create_dir_all(&dir.0).unwrap();
        let mut meta =
            serde_json::to_value(SessionMeta::new(ProviderKind::Codex, dir.0.clone(), None))
                .unwrap();
        meta["id"] = serde_json::json!("legacy-plan");
        meta["interaction_mode"] = serde_json::json!("plan");
        meta["approval_mode"] = serde_json::json!("full_access");
        fs::write(
            dir.0.join("sessions.json"),
            serde_json::to_vec(&serde_json::json!([meta])).unwrap(),
        )
        .unwrap();
        let log = br##"{"type":"turn_started","turn_id":"old-turn"}
{"ts":2,"event":{"type":"proposed_plan_delta","item_id":"old-plan","text":"# Draft"}}
{"ts":3,"event":{"type":"proposed_plan","item_id":"old-plan","markdown":"# Stored plan\n\nKeep this content."}}
{"ts":4,"event":{"type":"plan_resolved","item_id":"old-plan","resolution":"implemented"}}
{"ts":5,"event":{"type":"approval_resolved","request_id":"old-once","decision":"approve"}}
{"ts":6,"event":{"type":"approval_resolved","request_id":"old-session","decision":"approve_for_session"}}
{"ts":7,"event":{"type":"approval_resolved","request_id":"old-denied","decision":"deny"}}
{"ts":8,"event":{"type":"turn_completed","turn_id":"old-turn","status":"completed","usage":null}}
"##;
        fs::write(dir.0.join("legacy-plan.jsonl"), log).unwrap();
        let store = SessionStore::open_at(dir.0.clone()).unwrap();
        store
            .migrate(|_| {}, &std::sync::atomic::AtomicBool::new(false))
            .unwrap();
        let meta = store.load_index().unwrap().pop().unwrap();
        let events = store.read_events(&meta.id).unwrap();
        let unreadable: Vec<&str> = events
            .iter()
            .filter_map(|s| match &s.event {
                AgentEvent::UnreadableRecord { line } => Some(line.as_str()),
                _ => None,
            })
            .collect();
        let lines: Vec<&str> = std::str::from_utf8(log).unwrap().lines().collect();
        assert_eq!((events.len(), unreadable), (8, lines[1..7].to_vec()));
        let timeline = Timeline::fold_events(events);
        let shown: Vec<&str> = timeline
            .entries
            .iter()
            .filter_map(|e| match &e.content {
                EntryContent::Unreadable { line } => Some(line.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!((shown, timeline.turns.len()), (lines[1..7].to_vec(), 1));
        render_thread(&store, &meta, ThreadExportFormat::Markdown).unwrap();
        let export = render_thread(&store, &meta, ThreadExportFormat::Jsonl).unwrap();
        let (_, exported_log) =
            export.split_at(export.iter().position(|b| *b == b'\n').unwrap() + 1);
        assert_eq!(exported_log, log);
    }

    #[test]
    fn jsonl_export_is_its_header_and_then_the_event_log() {
        let dir = Dir::new("source");
        let source = SessionStore::open_at(dir.0.clone()).unwrap();
        let meta = fixture(&source);
        let exported =
            String::from_utf8(render_thread(&source, &meta, ThreadExportFormat::Jsonl).unwrap())
                .unwrap();
        let header: serde_json::Value =
            serde_json::from_str(exported.lines().next().unwrap()).unwrap();
        assert_eq!(
            (
                &header["type"],
                &header["version"],
                &header["attachments"],
                &header["redaction"]
            ),
            (
                &serde_json::json!("tcode_thread"),
                &serde_json::json!(1),
                &serde_json::json!("references_only"),
                &serde_json::json!("none")
            )
        );
        assert_eq!(
            exported.split_once('\n').unwrap().1.as_bytes(),
            source.read_event_log(&meta.id).unwrap()
        );
    }

    #[test]
    fn markdown_is_deterministic_and_matches_fixture_snapshot() {
        let dir = Dir::new("markdown");
        let store = SessionStore::open_at(dir.0.clone()).unwrap();
        let meta = fixture(&store);
        let rendered = render_thread(&store, &meta, ThreadExportFormat::Markdown).unwrap();
        assert_eq!(
            String::from_utf8(rendered).unwrap(),
            concat!(
                "# Export fixture\n\n",
                "- Format: Tcode Markdown export v1\n",
                "- Session ID: `session-export-1`\n",
                "- Provider/model: Claude Code / opus\n",
                "- Workspace: `/work/project`\n",
                "- Created: 100 (Unix seconds)\n",
                "- Updated: 200 (Unix seconds)\n",
                "- Attachments: referenced by recorded local path; file bytes are not embedded.\n",
                "- Privacy: no automatic redaction; recorded messages and tool summaries may contain sensitive data. Provider secrets and settings are not included.\n\n",
                "## Conversation\n\n",
                "- Project: `/work/project`\n",
                "- Original provider/model: Claude Code / opus\n",
                "- Completed turns: 1\n\n",
                "## Turn 1\n\n",
                "### User\n\n",
                "Inspect the project\n\n",
                "- `read_file` — src/main.rs — read 12 lines\n",
                "### Assistant\n\n",
                "The project is ready.\n\n",
                "### Current todo state\n\n",
                "Implementation order\n\n",
                "- [x] Inspect\n",
                "- [ ] Implement (in progress)\n\n",
                "---\n",
                "This is where the previous agent left off.\n\n",
                "## Attachment references\n\n",
                "- `/work/project/screenshot.png`\n",
            )
        );
    }

    #[test]
    fn markdown_keeps_the_full_tool_heavy_timeline() {
        let mut events = vec![ev::user("user", "Run every check")];
        for i in 0..512 {
            events.push(ev::completed(item::tool(
                &format!("tool-{i}"),
                &format!("check-{i}"),
                serde_json::json!({"path": format!("file-{i}.rs")}),
                Some(&format!("result-{i}")),
                ItemStatus::Completed,
            )));
        }
        events.push(ev::turn_done("turn"));
        let timeline = Timeline::fold_events(events);
        let mut meta = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/work"), None);
        meta.title = "Tool-heavy".into();

        let markdown = render_markdown(&meta, &timeline);
        assert!(markdown.contains("`check-0` — file-0.rs — result-0"));
        assert!(markdown.contains("`check-511` — file-511.rs — result-511"));
        assert!(!markdown.contains("earlier turns elided"));
    }
}

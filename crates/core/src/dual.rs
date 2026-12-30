use agent::{
    DualRole, FileChangeKind, ForkPoint, ItemContent, ItemStatus, OptionSelection, ProviderKind,
    ResumeCursor,
};

use crate::relay::{render_entry, render_plan, run_phase_lines, turn_ending};
use crate::session::{EntryContent, Timeline, TimelineEntry};

crate::serde_types! {
    pub struct Seat {
        provider: ProviderKind,
        ? profile_id: Option<String>,
        ? acp_agent_id: Option<String>,
        ? model: Option<String>,
        ? option_selections: Vec<OptionSelection>,
        ? resume_cursor: Option<ResumeCursor>,
        ? scheduled_wakes: Vec<agent::ScheduledWake>,
        ? pending_fork: Option<ForkPoint>,
        ? session_transfer_from: Option<String>,
        ? handoff_due: bool,
    }

    pub struct Dual {
        id: String,
        role: DualRole,
        other: Seat,
    }
}

impl Dual {
    pub fn directory_changed(&mut self, sessions_move: bool) {
        if !(sessions_move && self.other.provider.caps().session_move) {
            self.other.forget_session();
        }
    }
}

impl Seat {
    pub fn forget_session(&mut self) {
        self.resume_cursor = None;
        self.pending_fork = None;
        self.session_transfer_from = None;
        self.handoff_due = true;
    }
}

const LEAD_BRIEF: &str = include_str!("../../../assets/collaborations/dual_lead.md");
const EXECUTOR_BRIEF: &str = include_str!("../../../assets/collaborations/dual_executor.md");

pub fn brief(role: DualRole) -> &'static str {
    match role {
        DualRole::Lead => LEAD_BRIEF,
        DualRole::Executor => EXECUTOR_BRIEF,
    }
}

const TO_EXECUTOR: &str = "[dual] The decision model hands the work to you.";
const TO_LEAD: &str = "[dual] The executing model hands the work back to you.";
const EXECUTOR_ENDED: &str = "[dual] The executing model ended its turn. Check what it did against what the user asked, then answer the user or hand over again.";

pub fn hand_over_message(to: DualRole, note: Option<&str>) -> String {
    let opening = match (to, note) {
        (DualRole::Executor, _) => TO_EXECUTOR,
        (DualRole::Lead, Some(_)) => TO_LEAD,
        (DualRole::Lead, None) => EXECUTOR_ENDED,
    };
    match note {
        Some(note) => format!("{opening}\n\n{note}"),
        None => opening.to_owned(),
    }
}

pub fn opens_hand_over(text: &str) -> bool {
    [TO_EXECUTOR, TO_LEAD, EXECUTOR_ENDED]
        .iter()
        .any(|opening| text.starts_with(opening))
}

pub fn parse_hand_over(text: &str) -> Option<(DualRole, Option<&str>)> {
    if text == EXECUTOR_ENDED {
        return Some((DualRole::Lead, None));
    }
    let note = |opening: &str| text.strip_prefix(opening)?.strip_prefix("\n\n");
    note(TO_EXECUTOR)
        .map(|note| (DualRole::Executor, Some(note)))
        .or_else(|| note(TO_LEAD).map(|note| (DualRole::Lead, Some(note))))
}

const MISSED: &str = "The other model of this thread worked since your last turn. What it did follows, complete except for its private reasoning. It is part of this conversation: rely on it and do not repeat it.";
const WHOLE: &str = "You join a conversation already under way. It follows, complete except for private reasoning. Rely on it and do not repeat what was done.";

pub fn assemble_prompt(transcript: &str, whole: bool, message: &str) -> String {
    let opening = if whole { WHOLE } else { MISSED };
    format!(
        "{opening}\n\n<conversation>\n{transcript}</conversation>\n\n<message>\n{message}\n</message>"
    )
}

pub fn transcript(timeline: &Timeline, from: usize, max_bytes: usize) -> String {
    let entries = &timeline.entries[from.min(timeline.entries.len())..];
    let left_to = entries.first().and_then(|entry| match &entry.content {
        EntryContent::ProviderRelay { dual, .. } => dual.as_ref().map(|dual| dual.to),
        _ => None,
    });
    let written_by_the_reader = |content: &EntryContent| {
        matches!(content, EntryContent::Item(ItemContent::UserMessage { text, .. })
            if left_to.is_some() && parse_hand_over(text).map(|(to, _)| to) == left_to)
    };
    let mut blocks = Vec::new();
    let mut turn = None;
    for entry in entries {
        if turn.is_some_and(|turn| turn != entry.turn) {
            blocks.extend(turn.and_then(|turn| turn_ending(timeline, turn)));
        }
        turn = Some(entry.turn);
        let mut block = String::new();
        if !written_by_the_reader(&entry.content) {
            render_whole_entry(&mut block, entry);
        }
        if !block.is_empty() {
            blocks.push(block);
        }
    }
    blocks.extend(turn.and_then(|turn| turn_ending(timeline, turn)));
    let plan = render_plan(timeline);
    if !plan.is_empty() {
        blocks.push(plan);
    }
    newest_within(blocks, max_bytes)
}

fn newest_within(blocks: Vec<String>, max_bytes: usize) -> String {
    let whole: usize = blocks.iter().map(String::len).sum();
    if whole <= max_bytes {
        return blocks.concat();
    }
    let mut kept = Vec::new();
    let mut used = 0;
    for block in blocks.iter().rev() {
        let room = max_bytes - used;
        if block.len() > room {
            kept.push(&block[block.ceil_char_boundary(block.len() - room)..]);
            used = max_bytes;
            break;
        }
        used += block.len();
        kept.push(block);
    }
    kept.reverse();
    format!(
        "[The oldest {} of {whole} bytes were left out: they do not fit your context window.]\n\n{}",
        whole - used,
        kept.concat()
    )
}

fn tag(out: &mut String, name: &str, body: &str) {
    let body = body.trim_end_matches('\n');
    if !body.trim().is_empty() {
        out.push_str(&format!("<{name}>\n{body}\n</{name}>\n"));
    }
}

fn message(out: &mut String, name: &str, text: &str, attachments: &[String]) {
    if attachments.is_empty() {
        tag(out, name, text);
        return;
    }
    let files = attachments
        .iter()
        .map(|path| format!("[attached: {path}]"))
        .collect::<Vec<_>>()
        .join("\n");
    tag(out, name, &format!("{text}\n{files}"));
}

fn ending(status: ItemStatus) -> &'static str {
    match status {
        ItemStatus::Completed => "completed",
        ItemStatus::Failed => "failed",
        ItemStatus::Interrupted => "interrupted",
        ItemStatus::InProgress => "still running",
        ItemStatus::Declined => "declined",
    }
}

fn render_whole_entry(out: &mut String, entry: &TimelineEntry) {
    match &entry.content {
        EntryContent::Item(ItemContent::UserMessage { text, attachments }) => {
            match parse_hand_over(text) {
                Some((DualRole::Executor, note)) => {
                    tag(out, "handed_to_executing_model", note.unwrap_or_default())
                }
                Some((DualRole::Lead, note)) => {
                    tag(out, "handed_to_decision_model", note.unwrap_or_default())
                }
                None => message(out, "user", text, attachments),
            }
        }
        EntryContent::Steer {
            text, attachments, ..
        } => message(out, "user", text, attachments),
        EntryContent::Feedback { text } => tag(out, "user", text),
        EntryContent::Item(ItemContent::AssistantMessage { text, .. }) => {
            tag(out, "assistant", text)
        }
        EntryContent::Item(ItemContent::Plan { markdown }) => tag(out, "plan", markdown),
        EntryContent::Item(ItemContent::CommandExecution {
            command,
            input,
            output,
            exit_code,
            status,
        }) => {
            let ended = exit_code.map_or_else(
                || ending(*status).to_owned(),
                |code| format!("exit code {code}"),
            );
            out.push_str(&format!("<command>\n{command}\n"));
            for typed in input {
                out.push_str(&format!("[typed: {typed}]\n"));
            }
            out.push_str(&format!(
                "</command>\n<output of=\"command\" ended=\"{ended}\">\n"
            ));
            out.push_str(output.trim_end_matches('\n'));
            out.push_str("\n</output>\n");
        }
        EntryContent::Item(ItemContent::FileChange {
            changes,
            status,
            output,
            command,
        }) => {
            for change in changes {
                let kind = match change.kind {
                    FileChangeKind::Create => "created",
                    FileChangeKind::Modify => "modified",
                    FileChangeKind::Delete => "deleted",
                    FileChangeKind::Rename => "renamed",
                    FileChangeKind::Changed => "changed",
                };
                out.push_str(&format!(
                    "<file_change path=\"{}\" kind=\"{kind}\" ended=\"{}\">\n",
                    change.path,
                    ending(*status)
                ));
                if let Some(diff) = &change.diff {
                    out.push_str(diff.trim_end_matches('\n'));
                    out.push('\n');
                }
                out.push_str("</file_change>\n");
            }
            if let Some(command) = command {
                tag(out, "command", command);
            }
            if let Some(output) = output {
                tag(out, "output", output);
            }
        }
        EntryContent::Item(ItemContent::ToolCall {
            name,
            input,
            output,
            status,
            ..
        }) => {
            out.push_str(&format!(
                "<tool_call name=\"{name}\">\n{input}\n</tool_call>\n"
            ));
            out.push_str(&format!(
                "<output of=\"{name}\" ended=\"{}\">\n",
                ending(*status)
            ));
            if let Some(output) = output {
                out.push_str(output.trim_end_matches('\n'));
                out.push('\n');
            }
            out.push_str("</output>\n");
            tag(out, "agents", &run_phase_lines(entry).join("\n"));
        }
        EntryContent::Item(ItemContent::Subagent {
            agent_type,
            description,
            status,
            summary,
            ..
        }) => {
            out.push_str(&format!(
                "<subagent type=\"{agent_type}\" ended=\"{}\">\n{description}\n</subagent>\n",
                ending(*status)
            ));
            if let Some(summary) = summary {
                tag(out, "subagent_result", summary);
            }
        }
        EntryContent::Error { message, .. }
        | EntryContent::ProviderStartError { error: message } => tag(out, "error", message),
        EntryContent::Warning { message } => tag(out, "warning", message),
        EntryContent::ProviderRelay {
            dual: Some(_),
            moved_from,
            ..
        } => {
            if let Some(from) = moved_from {
                out.push_str(&format!(
                    "[The thread moved here from `{}`.]\n",
                    from.display()
                ));
            }
        }
        _ => render_entry(out, entry),
    }
}

#[cfg(test)]
mod tests {
    use agent::{AgentEvent, DualRelay, ThreadItem, TokenUsage, TurnStatus};

    use super::*;

    fn said(id: &str, content: ItemContent) -> AgentEvent {
        AgentEvent::ItemCompleted(ThreadItem::new(id, content))
    }

    fn turn(events: impl IntoIterator<Item = AgentEvent>) -> Vec<AgentEvent> {
        events
            .into_iter()
            .chain([AgentEvent::TurnCompleted {
                turn_id: String::new(),
                status: TurnStatus::Completed,
                usage: None,
            }])
            .collect()
    }

    fn passed(id: &str, to: DualRole) -> AgentEvent {
        AgentEvent::ProviderRelay {
            from_provider: ProviderKind::ClaudeCode,
            from_model: None,
            to_provider: ProviderKind::Codex,
            to_model: None,
            prompt: None,
            moved_from: None,
            left: None,
            dual: Some(DualRelay {
                id: id.into(),
                pair: "pair".into(),
                from: to.other(),
                to,
                note: None,
                whole: false,
                restarted: false,
                known_tokens: None,
                idle_ms: None,
            }),
        }
    }

    fn worked() -> Timeline {
        Timeline::fold_events(
            [
                turn([
                    said("u1", ItemContent::user("build it", Vec::new())),
                    said("t1", ItemContent::reasoning("private thought")),
                    said("a1", ItemContent::assistant("the plan")),
                ]),
                turn([
                    passed("to-executor", DualRole::Executor),
                    said(
                        "h1",
                        ItemContent::user(
                            hand_over_message(DualRole::Executor, Some("do the plan")),
                            Vec::new(),
                        ),
                    ),
                    said("t2", ItemContent::reasoning("other thought")),
                    said(
                        "c1",
                        ItemContent::CommandExecution {
                            command: "cargo test".into(),
                            input: Vec::new(),
                            output: "first line\nsecond line\n".into(),
                            exit_code: Some(1),
                            status: ItemStatus::Failed,
                        },
                    ),
                ]),
            ]
            .concat(),
        )
    }

    #[test]
    fn the_other_model_reads_the_work_in_full_without_the_reasoning() {
        let timeline = worked();
        let missed = transcript(
            &timeline,
            timeline.missed_from("pair", DualRole::Lead).unwrap(),
            usize::MAX,
        );
        assert!(missed.contains("cargo test") && missed.contains("first line\nsecond line"));
        assert!(missed.contains("exit code 1"));
        assert!(!missed.contains("the plan") && !missed.contains("thought"));

        let whole = transcript(&timeline, 0, usize::MAX);
        assert!(whole.contains("build it") && whole.contains("the plan\n</assistant>"));
        assert!(whole.contains("do the plan"));

        let cut = transcript(&timeline, 0, 80);
        assert!(cut.contains("were left out") && cut.contains("second line"));
        assert!(!cut.contains("build it"));
    }

    #[test]
    fn the_first_request_after_a_switch_is_measured() {
        let mut timeline = Timeline::default();
        let request = |prompt, cached| {
            AgentEvent::TokenUsage(TokenUsage {
                freshness: agent::ContextFreshness::Current,
                prompt_tokens: Some(prompt),
                cached_input_tokens: Some(cached),
                ..TokenUsage::default()
            })
        };
        let opened = |turn: &str| AgentEvent::TurnStarted {
            turn_id: turn.into(),
        };
        timeline.apply_at(None, &opened("planned"));
        timeline.apply_at(None, &request(7_000, 0));
        for event in turn([]) {
            timeline.apply_at(None, &event);
        }
        timeline.apply_at(None, &passed("to-executor", DualRole::Executor));
        timeline.apply_at(None, &opened("measured"));
        timeline.apply_at(Some(1), &request(9_000, 0));
        timeline.apply_at(Some(2), &request(9_500, 9_000));
        let first = timeline
            .entries
            .iter()
            .find_map(|entry| match &entry.content {
                EntryContent::ProviderRelay { first_request, .. } => *first_request,
                _ => None,
            });
        assert_eq!(
            first.map(|first| (first.prompt_tokens, first.cached_tokens)),
            Some((9_000, 0))
        );
        assert_eq!(
            timeline
                .last_prompt(DualRole::Executor)
                .map(|prompt| prompt.tokens),
            Some(9_500)
        );
        assert_eq!(
            timeline
                .last_prompt(DualRole::Lead)
                .map(|prompt| prompt.tokens),
            Some(7_000)
        );
    }
}

use std::path::Path;

use agent::{ItemContent, ItemStatus, PlanStepStatus, ProviderKind, Workflow};

use crate::session::{EntryContent, RunAgent, Timeline, TimelineEntry};

pub const RELAY_TRANSCRIPT_MAX_CHARS: usize = 60_000;
pub const RELAY_PREAMBLE: &str = "You are taking over an ongoing conversation another agent worked on. The transcript follows; continue seamlessly, do not re-introduce yourself or re-do completed work.";

pub fn has_meaningful_history(timeline: &Timeline) -> bool {
    timeline.turns.iter().enumerate().any(|(index, turn)| {
        turn.status == Some(agent::TurnStatus::Completed)
            || timeline
                .entries
                .iter()
                .any(|entry| entry.turn == index && is_provider_work(&entry.content))
    })
}

fn is_provider_work(content: &EntryContent) -> bool {
    match content {
        EntryContent::Item(
            ItemContent::AssistantMessage { text, .. } | ItemContent::Plan { markdown: text },
        ) => !text.trim().is_empty(),
        EntryContent::Item(
            ItemContent::CommandExecution { .. }
            | ItemContent::FileChange { .. }
            | ItemContent::ToolCall { .. }
            | ItemContent::Subagent { .. }
            | ItemContent::ImageRead { .. }
            | ItemContent::WebSearch { .. }
            | ItemContent::PlanModeEntered { .. }
            | ItemContent::Other { .. },
        ) => true,
        EntryContent::Item(ItemContent::UserMessage { .. } | ItemContent::Reasoning { .. })
        | EntryContent::Steer { .. }
        | EntryContent::Feedback { .. }
        | EntryContent::Error { .. }
        | EntryContent::ProviderStartError { .. }
        | EntryContent::Warning { .. }
        | EntryContent::RequestRetry { .. }
        | EntryContent::ProviderRelay { .. }
        | EntryContent::ContextCompacted(_)
        | EntryContent::ContextWindowChanged { .. }
        | EntryContent::SettingsKept
        | EntryContent::SessionMoved { .. }
        | EntryContent::ThreadMoved { .. }
        | EntryContent::Worktree { .. }
        | EntryContent::ControlAction(_)
        | EntryContent::Rewound(_)
        | EntryContent::RewindFailed { .. }
        | EntryContent::ModelChanged { .. }
        | EntryContent::Unreadable { .. }
        | EntryContent::Withheld { .. } => false,
    }
}

pub fn render_relay_transcript(
    timeline: &Timeline,
    project_path: &Path,
    original_provider: ProviderKind,
    original_model: Option<&str>,
    max_chars: usize,
) -> String {
    if !has_meaningful_history(timeline) {
        return String::new();
    }

    let completed_turns = timeline
        .turns
        .iter()
        .filter(|turn| turn.status == Some(agent::TurnStatus::Completed))
        .count();
    let (original_provider, original_model) = timeline
        .entries
        .iter()
        .find_map(|entry| match &entry.content {
            EntryContent::ProviderRelay {
                from_provider,
                from_model,
                ..
            } => Some((*from_provider, from_model.as_deref())),
            _ => None,
        })
        .unwrap_or((original_provider, original_model));
    let model = original_model.unwrap_or("provider default");
    let header = format!(
        "# Conversation relay\n\n- Project: `{}`\n- Original provider/model: {} / {}\n- Completed turns: {}\n",
        project_path.display(),
        original_provider.display_name(),
        model,
        completed_turns
    );
    let closing = "\n---\nThis is where the previous agent left off.\n";
    let mut turn_blocks = Vec::new();
    for turn in 0..timeline.turns.len() {
        let entries: Vec<&TimelineEntry> = timeline
            .entries
            .iter()
            .filter(|entry| entry.turn == turn)
            .map(AsRef::as_ref)
            .collect();
        let mut block = render_turn(turn + 1, &entries);
        if block.is_empty() {
            continue;
        }
        block.extend(turn_ending(timeline, turn));
        turn_blocks.push(block);
    }

    if let Some(last) = turn_blocks.last_mut() {
        last.push_str(&render_plan(timeline));
    }

    let full = format!("{}\n{}{}", header, turn_blocks.join("\n"), closing);
    if full.chars().count() <= max_chars {
        return full;
    }

    render_elided(timeline, &header, closing, &turn_blocks, max_chars)
}

pub(crate) fn turn_ending(timeline: &Timeline, turn: usize) -> Option<String> {
    let ending = match timeline.turns.get(turn)?.status {
        Some(agent::TurnStatus::Completed) => return None,
        Some(agent::TurnStatus::Interrupted) => "was interrupted before it completed",
        Some(agent::TurnStatus::Failed) => "failed before it completed",
        None => "was still running when the conversation was handed over",
    };
    Some(format!("> This turn {ending}.\n\n"))
}

pub(crate) fn render_plan(timeline: &Timeline) -> String {
    if timeline.plan_steps.is_empty() {
        return String::new();
    }
    let mut plan = String::from("### Current todo state\n\n");
    if let Some(explanation) = timeline.plan_explanation.as_deref() {
        plan.push_str(explanation.trim());
        plan.push_str("\n\n");
    }
    for step in &timeline.plan_steps {
        let marker = match step.status {
            PlanStepStatus::Completed => "x",
            PlanStepStatus::Pending | PlanStepStatus::InProgress => " ",
        };
        let suffix = if step.status == PlanStepStatus::InProgress {
            " (in progress)"
        } else {
            ""
        };
        plan.push_str(&format!("- [{marker}] {}{suffix}\n", step.step));
    }
    plan
}

pub fn assemble_relay_prompt(transcript: &str, user_message: &str) -> String {
    format!(
        "{RELAY_PREAMBLE}\n\n<conversation-transcript>\n{}\n</conversation-transcript>\n\n<new-user-message>\n{}\n</new-user-message>",
        transcript.trim(),
        user_message
    )
}

fn render_elided(
    timeline: &Timeline,
    header: &str,
    closing: &str,
    blocks: &[String],
    max_chars: usize,
) -> String {
    let first_user = timeline.first_user_message().unwrap_or("");
    let first = if first_user.is_empty() {
        String::new()
    } else {
        format!("## First user message\n\n{}\n\n", first_user)
    };
    let mut kept = Vec::new();
    let mut used = header.chars().count() + first.chars().count() + closing.chars().count() + 64;
    for block in blocks.iter().rev() {
        let len = block.chars().count() + 1;
        if used + len > max_chars && !kept.is_empty() {
            break;
        }
        if used + len > max_chars {
            kept.push(truncate_chars(block, max_chars.saturating_sub(used)));
            break;
        }
        kept.push(block.clone());
        used += len;
    }
    kept.reverse();
    let elided = blocks.len().saturating_sub(kept.len());
    let marker = format!("[... {elided} earlier turns elided ...]\n\n");
    let mut out = format!("{header}\n{first}{marker}{}{closing}", kept.join("\n"));
    if out.chars().count() > max_chars {
        out = truncate_chars(&out, max_chars);
    }
    out
}

fn push_section(body: &mut String, heading: &str, text: &str) {
    body.push_str("### ");
    body.push_str(heading);
    body.push_str("\n\n");
    body.push_str(text);
    body.push_str("\n\n");
}

fn render_turn(number: usize, entries: &[&TimelineEntry]) -> String {
    let mut body = String::new();
    for entry in entries {
        render_entry(&mut body, entry);
    }
    if body.is_empty() {
        String::new()
    } else {
        format!("## Turn {number}\n\n{body}")
    }
}

pub(crate) fn render_entry(body: &mut String, entry: &TimelineEntry) {
    match &entry.content {
        EntryContent::Item(ItemContent::UserMessage { text, .. })
        | EntryContent::Steer { text, .. } => {
            if !text.trim().is_empty() {
                push_section(body, "User", text);
            }
        }
        EntryContent::Item(ItemContent::AssistantMessage { text, .. })
            if !text.trim().is_empty() =>
        {
            push_section(body, "Assistant", text);
        }
        EntryContent::Item(ItemContent::AssistantMessage { .. }) => {}
        EntryContent::Feedback { text } if !text.trim().is_empty() => {
            push_section(body, "User", text);
        }
        EntryContent::Item(ItemContent::Plan { markdown }) if !markdown.trim().is_empty() => {
            push_section(body, "Plan", markdown);
        }
        EntryContent::Item(ItemContent::PlanModeEntered { reason }) => {
            let outcome = reason.as_deref().map(one_line).unwrap_or_default();
            activity(body, "plan_mode", "entered", &outcome);
        }
        EntryContent::Feedback { .. } | EntryContent::Item(ItemContent::Plan { .. }) => {}
        EntryContent::Item(ItemContent::CommandExecution {
            command,
            input: _,
            output,
            exit_code,
            status,
        }) => {
            let outcome = if let Some(code) = exit_code {
                format!("exit {code}: {}", one_line(output))
            } else {
                status_outcome(*status, output)
            };
            activity(body, "command", &one_line(command), &outcome);
        }
        EntryContent::Item(ItemContent::FileChange { changes, .. }) => {
            let target = changes
                .iter()
                .map(|change| change.path.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            activity(
                body,
                "file_change",
                &target,
                &format!("{} file(s) changed", changes.len()),
            );
        }
        EntryContent::Item(ItemContent::ToolCall {
            name,
            status,
            workflow: Some(workflow),
            ..
        }) => {
            let outcome = status_outcome(*status, workflow.summary.as_deref().unwrap_or(""));
            activity(body, name, &one_line(&workflow_title(workflow)), &outcome);
            for phase in run_phase_lines(entry) {
                body.push_str(&format!("  - {}\n", one_line(&phase)));
            }
        }
        EntryContent::Item(ItemContent::ToolCall {
            name,
            input,
            output,
            status,
            ..
        }) => {
            let target = tool_target(input);
            let outcome = status_outcome(*status, output.as_deref().unwrap_or(""));
            activity(body, name, &target, &outcome);
        }
        EntryContent::Item(ItemContent::Subagent {
            agent_type,
            description,
            status,
            summary,
            ..
        }) => {
            let outcome = status_outcome(*status, summary.as_deref().unwrap_or(""));

            activity(body, agent_type, &one_line(description), &outcome);
        }
        EntryContent::Error { message, .. }
        | EntryContent::ProviderStartError { error: message } => {
            activity(body, "error", "provider", &one_line(message));
        }
        EntryContent::Warning { message } => {
            activity(body, "warning", "provider", &one_line(message));
        }
        EntryContent::ProviderRelay {
            from_provider,
            from_model,
            to_provider,
            to_model,
            dual: Some(_),
            ..
        } => {
            let name = |provider: &agent::ProviderKind, model: &Option<String>| {
                model
                    .clone()
                    .unwrap_or_else(|| provider.display_name().to_owned())
            };
            body.push_str(&format!(
                "> {} handed over to {}.\n\n",
                name(from_provider, from_model),
                name(to_provider, to_model)
            ));
        }
        EntryContent::ProviderRelay {
            from_provider,
            to_provider,
            ..
        } => {
            body.push_str(&format!(
                "> Relayed from {} to {}.\n\n",
                from_provider.display_name(),
                to_provider.display_name()
            ));
        }
        EntryContent::ContextCompacted(c) => activity(
            body,
            "context",
            "provider",
            &format!(
                "{}; trigger={:?}; pre_tokens={:?}",
                if c.in_progress {
                    "compacting"
                } else {
                    "compacted"
                },
                c.trigger,
                c.pre_tokens
            ),
        ),
        EntryContent::ContextWindowChanged { window } => activity(
            body,
            "context",
            "provider",
            &format!("window set to {}", agent::context_window::format(*window)),
        ),
        EntryContent::SessionMoved { from, to } => activity(
            body,
            "move",
            "thread",
            &format!("moved from `{}` to `{}`", from.display(), to.display()),
        ),
        EntryContent::ThreadMoved {
            from_machine_name, ..
        } => activity(
            body,
            "move",
            "thread",
            &format!("moved to this machine from `{from_machine_name}`"),
        ),
        EntryContent::Worktree { request, answer } => activity(
            body,
            "worktree",
            "tcode",
            &crate::session::worktree_summary(request, answer),
        ),
        EntryContent::ModelChanged { .. }
        | EntryContent::RequestRetry { .. }
        | EntryContent::SettingsKept
        | EntryContent::Rewound(_)
        | EntryContent::RewindFailed { .. }
        | EntryContent::Unreadable { .. }
        | EntryContent::Withheld { .. } => {}
        EntryContent::ControlAction(action)
            if crate::control::action::is_receipt(&action.action) => {}
        EntryContent::ControlAction(action) => activity(
            body,
            "control",
            &action.actor_title,
            &format!(
                "{}{}",
                match &action.detail {
                    Some(detail) => format!("{}: {detail}", action.action),
                    None => action.action.clone(),
                },
                crate::control::recorded_suffix(action)
            ),
        ),
        EntryContent::Item(ItemContent::ImageRead { path, .. }) => activity(
            body,
            "image_view",
            path,
            &status_outcome(ItemStatus::Completed, ""),
        ),
        EntryContent::Item(ItemContent::WebSearch { query }) => activity(
            body,
            "web_search",
            &tool_target(&serde_json::json!({ "query": query })),
            &status_outcome(ItemStatus::Completed, ""),
        ),
        EntryContent::Item(ItemContent::Other {
            provider_kind,
            summary,
        }) => activity(
            body,
            provider_kind,
            &tool_target(&serde_json::json!({ "summary": summary })),
            &status_outcome(ItemStatus::Completed, ""),
        ),
        EntryContent::Item(ItemContent::Reasoning { .. }) => {}
    }
}

fn activity(out: &mut String, name: &str, target: &str, outcome: &str) {
    out.push_str(&format!(
        "- `{}` — {} — {}\n",
        one_line(name),
        if target.is_empty() {
            "(no target)"
        } else {
            target
        },
        if outcome.is_empty() {
            "completed"
        } else {
            outcome
        }
    ));
}

fn tool_target(input: &serde_json::Value) -> String {
    const KEYS: [&str; 6] = ["path", "file", "command", "query", "url", "target"];
    KEYS.iter()
        .find_map(|key| input.get(key).and_then(|value| value.as_str()))
        .map(one_line)
        .unwrap_or_else(|| one_line(&input.to_string()))
}

fn status_outcome(status: ItemStatus, output: &str) -> String {
    let output = one_line(output);
    let label = status_label(status);
    if output.is_empty() {
        label.into()
    } else if status == ItemStatus::Completed {
        output
    } else {
        format!("{label}: {output}")
    }
}

pub fn status_label(status: ItemStatus) -> &'static str {
    match status {
        ItemStatus::Failed => "failed",
        ItemStatus::Interrupted => "interrupted",
        ItemStatus::InProgress => "in progress",
        ItemStatus::Completed => "completed",
        ItemStatus::Declined => "declined",
    }
}

pub fn workflow_title(workflow: &Workflow) -> String {
    format!("{}: {}", workflow.name, workflow.description)
}

pub fn run_phase_lines(run: &TimelineEntry) -> Vec<String> {
    run.run_phases()
        .into_iter()
        .map(|listed| {
            let agents = listed
                .agents
                .into_iter()
                .map(run_agent_state)
                .collect::<Vec<_>>()
                .join(", ");
            match listed.phase {
                Some(phase) if agents.is_empty() => format!("{}: not started", phase.title),
                Some(phase) => format!("{}: {agents}", phase.title),
                None => agents,
            }
        })
        .collect()
}

fn run_agent_state(agent: &RunAgent) -> String {
    let ItemContent::Subagent {
        description,
        status,
        ..
    } = &agent.content
    else {
        return String::new();
    };
    let queued = agent.place().is_some_and(|place| place.queued);
    let state = match status {
        ItemStatus::InProgress if queued => "queued",
        status => status_label(*status),
    };
    format!("{description} ({state})")
}

pub(crate) fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn truncate_chars(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent::test_support::{ev, item};
    use agent::{ItemStatus, RunPlace, TurnStatus};
    use std::path::Path;

    fn render(tl: &Timeline, max_chars: usize) -> String {
        render_relay_transcript(
            tl,
            Path::new("/work/project"),
            ProviderKind::ClaudeCode,
            Some("opus"),
            max_chars,
        )
    }

    #[test]
    fn transcript_preserves_turn_and_message_order() {
        let tl = Timeline::fold_events([
            ev::user("u1", "first request"),
            ev::assistant("a1", "first answer"),
            ev::turn_done("t1"),
            ev::user("u2", "second request"),
            ev::assistant("a2", "second answer"),
            ev::turn_done("t2"),
        ]);
        let t = render(&tl, 60_000);
        let pos = [
            "first request",
            "first answer",
            "second request",
            "second answer",
        ]
        .map(|s| t.find(s).unwrap());
        assert!(pos.windows(2).all(|p| p[0] < p[1]));
        assert!(
            t.contains("Original provider/model: Claude Code / opus")
                && t.contains("Completed turns: 2")
        );
    }

    #[test]
    fn a_workflow_run_is_told_by_its_phases_and_agents_not_its_script() {
        let agent = |index, label, phase, queued| {
            let place = RunPlace {
                phase,
                queued,
                ..RunPlace::default()
            };
            let status = if queued {
                ItemStatus::InProgress
            } else {
                ItemStatus::Completed
            };
            ev::started(item::run_agent("run", index, label, status, place))
        };
        let tl = Timeline::fold_events([
            ev::user("u1", "sweep"),
            ev::started(item::workflow_run(
                "run",
                &["Dust", "Wax"],
                ItemStatus::InProgress,
            )),
            agent(1, "top", Some(1), false),
            agent(2, "bottom", Some(1), true),
            agent(3, "bin", None, false),
        ]);
        let t = render(&tl, 60_000);
        assert!(
            t.contains(
                "- `Workflow` — sweep: Sweep the shelves — in progress\n  - bin (completed)\n  - Dust: top (completed), bottom (queued)\n  - Wax: not started\n"
            ),
            "{t}"
        );
        assert!(!t.contains("agent('"), "{t}");
    }

    #[test]
    fn work_activity_is_compacted_to_one_line_with_error_outcome() {
        let tl = Timeline::fold_events([
            ev::user("u1", "run it"),
            ev::completed(item::tool(
                "tool",
                "read_file",
                serde_json::json!({"path": "src/main.rs"}),
                Some("line one\nline two"),
                ItemStatus::Completed,
            )),
            ev::completed(item::tool(
                "failed",
                "build",
                serde_json::json!({"target": "workspace"}),
                Some("compiler error\nmore detail"),
                ItemStatus::Failed,
            )),
            ev::turn_done("t1"),
        ]);
        let t = render(&tl, 60_000);
        assert!(t.contains("`read_file` — src/main.rs — line one line two"));
        assert!(t.contains("`build` — workspace — failed: compiler error more detail"));
        assert!(!t.contains("line one\nline two"));
    }

    #[test]
    fn oversized_transcript_keeps_first_user_and_recent_turns() {
        let huge = "middle ".repeat(2_000);
        let tl = Timeline::fold_events([
            ev::user("u1", "keep this first request"),
            ev::assistant("a1", "old answer"),
            ev::turn_done("t1"),
            ev::user("u2", "middle request"),
            ev::assistant("a2", &huge),
            ev::turn_done("t2"),
            ev::user("u3", "keep this recent request"),
            ev::assistant("a3", "keep this recent answer"),
            ev::turn_done("t3"),
        ]);
        let t = render(&tl, 1_000);
        assert!(t.chars().count() <= 1_000);
        assert!(
            t.contains("keep this first request")
                && t.contains("keep this recent request")
                && t.contains("keep this recent answer")
        );
        assert!(t.contains("[... 2 earlier turns elided ...]") && !t.contains("middle request"));
    }

    #[test]
    fn an_unfinished_turn_with_provider_work_is_relayed_with_a_note() {
        let running = Timeline::fold_events([
            ev::turn_started("t1"),
            ev::user("u1", "compare them"),
            ev::assistant("a1", "They differ in"),
        ]);
        assert!(has_meaningful_history(&running));
        let t = render(&running, 60_000);
        assert!(
            t.contains("They differ in")
                && t.contains("still running when the conversation was handed over")
        );

        let interrupted = Timeline::fold_events([
            ev::turn_started("t1"),
            ev::user("u1", "compare them"),
            ev::assistant("a1", "They differ in"),
            ev::turn_end("t1", TurnStatus::Interrupted),
        ]);
        assert!(has_meaningful_history(&interrupted));
        assert!(render(&interrupted, 60_000).contains("interrupted before it completed"));

        let opening =
            Timeline::fold_events([ev::turn_started("t1"), ev::user("u1", "compare them")]);
        assert!(!has_meaningful_history(&opening) && render(&opening, 60_000).is_empty());
    }

    #[test]
    fn a_relayed_thread_carries_what_was_typed() {
        let tl = Timeline::fold_events([
            ev::user("u1", "answer the prompt"),
            agent::AgentEvent::ControlAction(agent::ControlAction {
                actor_thread_id: "self".into(),
                actor_title: "Setup".into(),
                actor_machine: None,
                action: "terminal_input".into(),
                detail: Some("1766563201".into()),
                message_id: None,
                due: None,
                delivery: None,
                terminal: Some(1766563201),
                text: Some("y\r".into()),
                command: None,
                cut: Some(12),
            }),
            ev::assistant("a1", "Answered."),
            ev::turn_done("t1"),
        ]);
        let relayed = render(&tl, 60_000);
        assert!(
            relayed.contains(r#"terminal_input: 1766563201 "y\r" (+12 bytes)"#),
            "{relayed}"
        );
    }
}

use super::*;
use crate::tool_output::value_strings as strings;

pub(super) fn map_item(item: &Value) -> Option<ThreadItem> {
    let id = item.str_at("id")?.to_owned();
    let provider_kind = item.str_at("type").unwrap_or("unknown");
    if provider_kind == "userMessage" {
        log::debug!("suppressing provider-echoed userMessage item {id}");
        return None;
    }
    let content = match provider_kind {
        "agentMessage" if has_async_questions(item) => ItemContent::ToolCall {
            image_reads: Vec::new(),
            name: ASYNC_QUESTION_TOOL.into(),
            input: json!({ "questions": item.get("questions").cloned().unwrap_or_default() }),
            output: None,
            status: ItemStatus::Completed,
            family: question_family(ASYNC_QUESTION_TOOL, item, None).map(Box::new),
            workflow: None,
        },
        "plan" | "proposed_plan" => ItemContent::plan(string_field(item, "text")),
        "agentMessage" => ItemContent::assistant(string_field(item, "text")),
        "reasoning" => {
            let mut parts = strings(item.get("summary"));
            parts.extend(strings(item.get("content")));
            ItemContent::reasoning(parts.join("\n"))
        }
        "commandExecution" => ItemContent::command(
            shell_script(&string_field(item, "command")),
            string_field(item, "aggregatedOutput"),
            item.i32_at("exitCode"),
            map_status(item.str_at("status")),
        ),
        "fileChange" => ItemContent::file_change(
            item.arr_slice("changes")
                .iter()
                .filter_map(map_file_change)
                .collect(),
            map_status(item.str_at("status")),
        ),
        "mcpToolCall" | "dynamicToolCall" => {
            let result = item
                .get(if provider_kind == "mcpToolCall" {
                    "result"
                } else {
                    "contentItems"
                })
                .filter(|value| !value.is_null());
            let ToolOutput { text, images } =
                result.map(ToolOutput::from_content).unwrap_or_default();
            ItemContent::ToolCall {
                image_reads: images,
                name: if provider_kind == "mcpToolCall" {
                    format!(
                        "{}/{}",
                        string_field(item, "server"),
                        string_field(item, "tool")
                    )
                } else {
                    string_field(item, "tool")
                },
                input: item.get("arguments").cloned().unwrap_or(Value::Null),
                output: item
                    .str_ptr_owned("/error/message")
                    .or(result.map(|_| text)),
                status: map_status(item.str_at("status")),
                family: None,
                workflow: None,
            }
        }
        "collabAgentToolCall" => ItemContent::tool_call(
            string_field(item, "tool"),
            collab_tool_input(item),
            item.obj_at("agentsStates")
                .filter(|states| !states.is_empty())
                .map(|_| item["agentsStates"].to_string()),
            map_status(item.str_at("status")),
        ),
        "imageView" => ItemContent::ImageRead {
            path: string_field(item, "path"),
            image: None,
        },
        "webSearch" => {
            let query = string_field(item, "query");
            let mut input = serde_json::Map::new();
            input.insert("query".into(), query.clone().into());
            if let Some(action) = item.get("action").filter(|action| !action.is_null()) {
                input.insert("action".into(), action.clone());
            }
            ItemContent::ToolCall {
                image_reads: Vec::new(),
                name: provider_kind.into(),
                input: Value::Object(input),
                output: item
                    .get("results")
                    .filter(|results| {
                        results
                            .as_array()
                            .is_some_and(|results| !results.is_empty())
                    })
                    .map(Value::to_string),
                status: ItemStatus::InProgress,
                family: Some(Box::new(ToolFamily::WebSearch { query, links: None })),
                workflow: None,
            }
        }
        "sleep" => ItemContent::ToolCall {
            image_reads: Vec::new(),
            name: "sleep".into(),
            input: json!({ "duration_ms": item.get("durationMs").cloned().unwrap_or(Value::Null) }),
            output: None,
            status: map_status(item.str_at("status")),
            family: item
                .u64_at("durationMs")
                .map(|duration_ms| Box::new(ToolFamily::Wait { duration_ms })),
            workflow: None,
        },
        "imageGeneration" => image_generation(item),
        _ => ItemContent::Other {
            provider_kind: provider_kind.into(),
            summary: serde_json::to_string(item).unwrap_or_else(|_| provider_kind.into()),
        },
    };
    Some(ThreadItem::new(id, content))
}

pub(super) fn lifecycle_item(method: &str, value: &Value) -> Option<ThreadItem> {
    let mut item = map_item(value)?;
    if method == "item/completed"
        && value.get("status").is_none()
        && let ItemContent::ToolCall { status, .. } = &mut item.content
    {
        *status = ItemStatus::Completed;
    }
    Some(item)
}

pub fn image_generation(item: &Value) -> ItemContent {
    let picture = item
        .non_empty_str("result")
        .and_then(|data| crate::tool_output::image(Some("image/png"), data))
        .map(|picture| Attachment {
            source_path: item.non_empty_owned("savedPath"),
            ..picture
        });
    let mut input = serde_json::Map::new();
    if let Some(prompt) = item.non_empty_str("revisedPrompt") {
        input.insert("revised_prompt".into(), prompt.into());
    }
    let inputs: Vec<Value> = item
        .arr_slice("inputImages")
        .iter()
        .filter_map(|image| image.get("path").cloned())
        .collect();
    if !inputs.is_empty() {
        input.insert("input_images".into(), Value::Array(inputs));
    }
    let failure = item.get("failure").filter(|failure| !failure.is_null());
    let status = match map_status(item.str_at("status")) {
        _ if failure.is_some() => ItemStatus::Failed,
        ItemStatus::InProgress if picture.is_some() => ItemStatus::Completed,
        status => status,
    };
    ItemContent::ToolCall {
        image_reads: picture.into_iter().collect(),
        name: "image_generation".into(),
        input: Value::Object(input),
        output: failure.map(Value::to_string),
        status,
        family: Some(Box::new(ToolFamily::ImageGeneration {
            prompt: item.non_empty_owned("revisedPrompt"),
        })),
        workflow: None,
    }
}

pub fn question_family(name: &str, input: &Value, output: Option<&str>) -> Option<ToolFamily> {
    let asked = input.array_at("questions")?;
    let answered: Option<Value> = output.and_then(|output| serde_json::from_str(output).ok());
    let questions =
        match name {
            "request_user_input" => asked
                .iter()
                .filter_map(|question| {
                    Some(AskedQuestion {
                        question: question.str_owned("question")?,
                        options: crate::tool_output::parse_user_input_options(question),
                        answers: crate::tool_output::value_strings(question.str_at("id").and_then(
                            |id| answered.as_ref()?.get("answers")?.get(id)?.get("answers"),
                        )),
                    })
                })
                .collect(),
            ASYNC_QUESTION_TOOL => asked
                .iter()
                .filter_map(|question| {
                    Some(AskedQuestion {
                        question: question.str_owned("title")?,
                        options: crate::tool_output::value_strings(question.get("options"))
                            .into_iter()
                            .map(crate::elicitation::plain_option)
                            .collect(),
                        answers: Vec::new(),
                    })
                })
                .collect(),
            _ => return None,
        };
    Some(ToolFamily::Question { questions })
}

pub fn typed_lines(pending: &mut String, stdin: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for character in stdin.chars() {
        match character {
            '\r' | '\n' => {
                let line = pending.trim();
                if !line.is_empty() {
                    lines.push(line.to_owned());
                }
                pending.clear();
            }
            '\u{3}' => pending.clear(),
            '\u{8}' | '\u{7f}' => {
                pending.pop();
            }
            other => pending.push(other),
        }
    }
    lines
}

pub fn rollout_command(item: &Value) -> ItemContent {
    let argv: Vec<&str> = item
        .array_at("command")
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    ItemContent::command(
        shell_script(&shell_words::join(argv)),
        string_field(item, "aggregated_output"),
        item.i32_at("exit_code"),
        map_status(item.str_at("status")),
    )
}

pub fn rollout_file_changes(changes: &Value) -> Vec<FileChange> {
    let mut changes: Vec<FileChange> = changes
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(path, change)| {
            let move_path = change.str_at("move_path");
            let diff = match (change.str_at("type"), move_path) {
                (Some("update"), Some(to)) => format!(
                    "{}\n\nMoved to: {to}",
                    change.str_at("unified_diff").unwrap_or_default()
                ),
                (Some("update"), None) => change.str_owned("unified_diff").unwrap_or_default(),
                _ => change.str_owned("content").unwrap_or_default(),
            };
            map_file_change(&json!({
                "path": path,
                "kind": {"type": change.get("type"), "move_path": move_path},
                "diff": diff,
            }))
        })
        .collect();
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    changes
}

pub fn rollout_patch_output(record: &Value) -> Option<String> {
    let printed: Vec<&str> = ["stdout", "stderr"]
        .into_iter()
        .filter_map(|stream| record.non_empty_str(stream))
        .collect();
    (!printed.is_empty()).then(|| printed.join("\n"))
}

pub fn rollout_status(status: Option<&str>) -> ItemStatus {
    map_status(status)
}

pub(super) fn collab_tool_input(item: &Value) -> Value {
    let mut input = serde_json::Map::new();
    for key in [
        "senderThreadId",
        "receiverThreadIds",
        "prompt",
        "model",
        "reasoningEffort",
    ] {
        if let Some(value) = item.get(key).filter(|value| !value.is_null()) {
            input.insert(key.to_owned(), value.clone());
        }
    }
    let summary = item.non_empty_owned("prompt").or_else(|| {
        item.array_at("receiverThreadIds")
            .map(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|ids| !ids.is_empty())
    });
    if let Some(summary) = summary {
        input.insert("summary".into(), Value::String(summary));
    }
    Value::Object(input)
}

pub(super) fn find_subagent_activity(value: &Value) -> Option<&Value> {
    value
        .get("item")
        .filter(|item| item.str_at("type") == Some("subAgentActivity"))
}

pub(super) fn item_status(content: &ItemContent) -> ItemStatus {
    content.status().unwrap_or(ItemStatus::Completed)
}

pub(super) fn item_summary(content: &ItemContent) -> Option<String> {
    match content {
        ItemContent::ToolCall { output, .. } => output.clone(),
        _ => None,
    }
}

pub(super) fn shell_script(command: &str) -> String {
    let Ok(argv) = shell_words::split(command) else {
        return command.to_owned();
    };
    match argv.as_slice() {
        [shell, flag, script]
            if flag == "-lc"
                && matches!(
                    std::path::Path::new(shell)
                        .file_name()
                        .and_then(|name| name.to_str()),
                    Some("bash" | "zsh" | "sh")
                ) =>
        {
            script.clone()
        }
        _ => command.to_owned(),
    }
}

pub(super) fn string_field(value: &Value, field: &str) -> String {
    value
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub(super) fn notification_turn_id(params: &Value, active_turn: &Option<String>) -> Option<String> {
    params.str_owned("turnId").or_else(|| active_turn.clone())
}

pub(super) fn map_goal(goal: &Value) -> Option<Goal> {
    let status = match goal.str_at("status")? {
        "active" => GoalStatus::Active,
        "paused" => GoalStatus::Paused,
        "blocked" => GoalStatus::Blocked,
        "usageLimited" => GoalStatus::UsageLimited,
        "budgetLimited" => GoalStatus::BudgetLimited,
        "complete" => GoalStatus::Complete,
        _ => return None,
    };
    Some(Goal {
        objective: goal.str_owned("objective")?,
        status,
        tokens_used: goal.u64_at("tokensUsed"),
        token_budget: goal.u64_at("tokenBudget"),
        time_used_secs: goal.u64_at("timeUsedSeconds"),
        checks: None,
        last_check: None,
    })
}

pub(super) fn goal_status_wire(status: GoalStatus) -> &'static str {
    match status {
        GoalStatus::Active => "active",
        GoalStatus::Paused => "paused",
        GoalStatus::Blocked => "blocked",
        GoalStatus::UsageLimited => "usageLimited",
        GoalStatus::BudgetLimited => "budgetLimited",
        GoalStatus::Complete => "complete",
    }
}

pub fn rollout_plan(arguments: &Value) -> Option<(Option<String>, Vec<PlanStep>)> {
    let steps = arguments
        .array_at("plan")?
        .iter()
        .filter_map(|step| parse_plan_step(step, "in_progress"))
        .collect();
    let explanation = arguments.str_owned("explanation");
    Some((explanation, steps))
}

pub(super) fn map_plan_step(step: &Value) -> Option<PlanStep> {
    parse_plan_step(step, "inProgress")
}

fn parse_plan_step(step: &Value, in_progress_key: &str) -> Option<PlanStep> {
    let status = match step.str_at("status")? {
        "pending" => PlanStepStatus::Pending,
        s if s == in_progress_key => PlanStepStatus::InProgress,
        "completed" => PlanStepStatus::Completed,
        _ => return None,
    };
    Some(PlanStep {
        step: step.str_at("step")?.to_owned(),
        status,
    })
}

pub(super) fn map_status(status: Option<&str>) -> ItemStatus {
    match status {
        Some("completed") => ItemStatus::Completed,
        Some("failed") => ItemStatus::Failed,
        Some("interrupted") => ItemStatus::Interrupted,
        Some("declined") => ItemStatus::Declined,
        _ => ItemStatus::InProgress,
    }
}

pub(super) fn map_file_change(change: &Value) -> Option<FileChange> {
    let kind_value = change.get("kind").unwrap_or(&Value::Null);
    let kind_type = kind_value.str_at("type").unwrap_or("update");
    let kind = match kind_type {
        "add" => FileChangeKind::Create,
        "delete" => FileChangeKind::Delete,
        "update" if kind_value.get("move_path").is_some_and(|v| !v.is_null()) => {
            FileChangeKind::Rename
        }
        _ => FileChangeKind::Modify,
    };
    let mut change = FileChange {
        path: change.str_at("path")?.to_owned(),
        kind,
        diff: change.str_owned("diff"),
    };
    normalize_file_change_diff(&mut change);
    Some(change)
}

pub(super) fn normalize_file_change_diff(change: &mut FileChange) {
    let sign = match change.kind {
        FileChangeKind::Create => '+',
        FileChangeKind::Delete => '-',
        _ => return,
    };
    let Some(content) = change.diff.as_ref().filter(|content| !content.is_empty()) else {
        return;
    };
    let lines = content.split_inclusive('\n').count();
    let mut patch = if sign == '+' {
        format!("@@ -0,0 +1,{lines} @@\n")
    } else {
        format!("@@ -1,{lines} +0,0 @@\n")
    };
    for line in content.split_inclusive('\n') {
        patch.push(sign);
        patch.push_str(line);
    }
    if !content.ends_with('\n') {
        patch.push_str("\n\\ No newline at end of file\n");
    }
    change.diff = Some(patch);
}

pub(super) fn notice_text(summary: &str, params: &Value) -> String {
    match params.str_at("details") {
        Some(details) => format!("{summary}\n{details}"),
        None => summary.to_owned(),
    }
}

pub(super) fn map_usage(value: &Value) -> Option<TokenUsage> {
    let last = value.get("last")?;
    Some(TokenUsage {
        freshness: crate::ContextFreshness::Current,
        context_window: value.u64_at("modelContextWindow"),
        total_processed_tokens: value.u64_ptr("/total/totalTokens"),
        input_tokens: last.u64_at("inputTokens"),
        cached_input_tokens: last.u64_at("cachedInputTokens"),
        output_tokens: last.u64_at("outputTokens"),
        used_tokens: last.u64_at("totalTokens"),
        prompt_tokens: last.u64_at("inputTokens"),
        ..TokenUsage::default()
    })
}

pub(super) fn model_reroute(params: &Value) -> Option<AgentEvent> {
    Some(AgentEvent::ServedModel {
        model: params.str_owned("toModel")?,
        from: params.str_owned("fromModel"),
        reason: params.str_owned("reason"),
    })
}

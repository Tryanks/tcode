use super::*;

pub(super) enum ClaudeRequestType {
    FileRead,
    ExecCommand,
    FileChange,
    ToolUse,
}

pub(crate) fn is_agent_tool(normalized: &str) -> bool {
    matches!(normalized, "agent" | "task")
}

pub(crate) fn spawned_subagent(input: &Value) -> ItemContent {
    ItemContent::Subagent {
        agent_type: input
            .str_at("subagent_type")
            .unwrap_or("subagent")
            .to_owned(),
        description: subagent_description(input),
        status: ItemStatus::InProgress,
        summary: None,
        model: input
            .str_at("model")
            .filter(|model| !model.is_empty())
            .map(str::to_owned),
        effort: None,
    }
}

pub(super) fn subagent_description(input: &Value) -> String {
    input
        .str_at("description")
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            input
                .str_at("prompt")
                .map(|prompt| prompt.chars().take(200).collect())
                .unwrap_or_default()
        })
}

pub(super) const ENTER_PLAN_MODE: &str = "EnterPlanMode";
pub(super) const EXIT_PLAN_MODE: &str = "ExitPlanMode";

pub(super) fn plan_markdown(input: &Value) -> String {
    input.str_at("plan").unwrap_or_default().to_owned()
}

pub(super) fn classify_claude_tool(name: &str) -> ClaudeRequestType {
    match name {
        "Read" | "Glob" | "Grep" | "WebSearch" => ClaudeRequestType::FileRead,
        "Bash" | "PowerShell" => ClaudeRequestType::ExecCommand,
        "Write" | "Edit" | "NotebookEdit" => ClaudeRequestType::FileChange,
        _ => ClaudeRequestType::ToolUse,
    }
}

pub(super) fn approval_detail(tool_name: &str, input: &Value) -> String {
    if let Some(cmd) = input.str_at("command") {
        let clipped: String = cmd.trim().chars().take(400).collect();
        return format!("{tool_name}: {clipped}");
    }
    if is_agent_tool(&tool_name.to_lowercase()) {
        let body = subagent_description(input);
        return match input.str_at("subagent_type").filter(|s| !s.is_empty()) {
            Some(subtype) => format!("{subtype}: {body}"),
            None => body,
        };
    }
    let json = serde_json::to_string(input).unwrap_or_default();
    if json.chars().count() <= 400 {
        format!("{tool_name}: {json}")
    } else {
        let clipped: String = json.chars().take(397).collect();
        format!("{tool_name}: {clipped}...")
    }
}

pub(super) enum PendingUserInput {
    AskUserQuestion {
        questions: Value,
    },
    Elicitation {
        fields: Vec<crate::elicitation::FormField>,
    },
}

pub(super) fn file_changes(name: &str, input: &Value) -> Vec<FileChange> {
    let path = input
        .get("file_path")
        .or_else(|| input.get("notebook_path"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    match name {
        "Write" => {
            let content = input.str_at("content").unwrap_or("");
            vec![FileChange {
                path,
                kind: FileChangeKind::Create,
                diff: (!content.is_empty()).then(|| {
                    content
                        .lines()
                        .map(|l| format!("+{l}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                }),
            }]
        }
        "Edit" => {
            let old = input.str_at("old_string").unwrap_or("");
            let new = input.str_at("new_string").unwrap_or("");
            let mut diff = String::new();
            for l in old.lines() {
                diff.push('-');
                diff.push_str(l);
                diff.push('\n');
            }
            for l in new.lines() {
                diff.push('+');
                diff.push_str(l);
                diff.push('\n');
            }
            vec![FileChange {
                path,
                kind: FileChangeKind::Modify,
                diff: (!diff.is_empty()).then(|| diff.trim_end().to_string()),
            }]
        }
        _ => vec![FileChange {
            path,
            kind: FileChangeKind::Modify,
            diff: None,
        }],
    }
}

pub fn command_changes(command_id: &str, tool_use_result: Option<&Value>) -> Option<ThreadItem> {
    let edit_diff = tool_use_result?.get("bashEditDiff")?;
    let list = |key: &str| edit_diff.get(key).and_then(Value::as_array);
    let flag = |file: &Value, key: &str| file.get(key).and_then(Value::as_bool) == Some(true);
    let mut changes: Vec<FileChange> = list("files")
        .into_iter()
        .flatten()
        .filter_map(|file| {
            Some(FileChange {
                path: file.get("filePath")?.as_str()?.to_owned(),
                kind: if flag(file, "created") {
                    FileChangeKind::Create
                } else if flag(file, "deleted") {
                    FileChangeKind::Delete
                } else {
                    FileChangeKind::Modify
                },
                diff: file.get("hunks").and_then(render_structured_patch),
            })
        })
        .collect();
    for path in list("changedFiles")
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !changes.iter().any(|change| change.path == path) {
            changes.push(FileChange {
                path: path.to_owned(),
                kind: FileChangeKind::Changed,
                diff: None,
            });
        }
    }
    (!changes.is_empty()).then(|| {
        ThreadItem::new(
            format!("{command_id}:changes"),
            ItemContent::FileChange {
                changes,
                status: ItemStatus::Completed,
                output: None,
                command: Some(command_id.to_owned()),
            },
        )
    })
}

pub(super) fn render_structured_patch(value: &Value) -> Option<String> {
    let hunks = value.as_array()?;
    let mut rendered = Vec::new();
    for hunk in hunks {
        let old_start = hunk.u64_at("oldStart")?;
        let old_lines = hunk.u64_at("oldLines")?;
        let new_start = hunk.u64_at("newStart")?;
        let new_lines = hunk.u64_at("newLines")?;
        rendered.push(format!(
            "@@ -{old_start},{old_lines} +{new_start},{new_lines} @@"
        ));
        rendered.extend(
            hunk.array_at("lines")?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned),
        );
    }
    (!rendered.is_empty()).then(|| rendered.join("\n"))
}

pub(super) fn result_status(msg: &Value) -> TurnStatus {
    if msg.str_at("subtype") == Some("success")
        && msg.get("is_error").and_then(Value::as_bool) != Some(true)
    {
        TurnStatus::Completed
    } else {
        TurnStatus::Failed
    }
}

pub(super) fn map_usage(usage: &Value, model_usage: Option<&Value>) -> TokenUsage {
    let get = |k: &str| usage.get(k).and_then(Value::as_u64);
    let input = get("input_tokens");
    let cache_read = get("cache_read_input_tokens");
    let cache_creation = get("cache_creation_input_tokens");
    let output = get("output_tokens");

    let used = [input, cache_read, cache_creation, output]
        .into_iter()
        .flatten()
        .sum::<u64>();
    let used_tokens = (used > 0).then_some(used);

    let context_window = model_usage
        .and_then(Value::as_object)
        .and_then(|m| m.values().filter_map(|v| v.u64_at("contextWindow")).max());

    TokenUsage {
        context_window,
        input_tokens: input,
        cached_input_tokens: cache_read,
        output_tokens: output,
        used_tokens,
        ..TokenUsage::default()
    }
}

pub(super) fn parse_provider_commands(init: &Value) -> Vec<ProviderCommand> {
    let mut out = Vec::new();
    let mut push = |field: &str, kind: ProviderCommandKind| {
        if let Some(names) = init.get(field).and_then(Value::as_array) {
            for name in names.iter().filter_map(Value::as_str) {
                let name = name.trim();
                if !name.is_empty() {
                    out.push(ProviderCommand {
                        name: name.to_owned(),
                        description: None,
                        kind,
                    });
                }
            }
        }
    };
    push("slash_commands", ProviderCommandKind::Command);
    push("skills", ProviderCommandKind::Skill);
    out
}

pub(super) fn pushed_provider_commands(
    pushed: &[Value],
    skills: &[String],
) -> Vec<ProviderCommand> {
    let mut commands = Vec::new();
    let mut pushed_skills = Vec::new();
    for command in pushed {
        let Some(name) = command
            .str_at("name")
            .map(str::trim)
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let description = command
            .str_at("description")
            .filter(|description| !description.trim().is_empty())
            .map(str::to_owned);
        let aliases = command.array_at("aliases");
        let skill = skills.iter().find(|skill| {
            *skill == name
                || aliases.is_some_and(|aliases| {
                    aliases
                        .iter()
                        .any(|alias| alias.as_str() == Some(skill.as_str()))
                })
        });
        if let Some(skill) = skill {
            pushed_skills.push(ProviderCommand {
                name: skill.clone(),
                description: description.clone(),
                kind: ProviderCommandKind::Skill,
            });
        }
        commands.push(ProviderCommand {
            name: name.to_owned(),
            description,
            kind: ProviderCommandKind::Command,
        });
    }
    commands.extend(pushed_skills);
    commands
}

pub fn todo_plan(name: &str, input: &Value) -> Option<Vec<PlanStep>> {
    is_todo_tool(name)
        .then(|| extract_plan_steps_from_todo(input))
        .flatten()
}

pub(super) fn is_todo_tool(name: &str) -> bool {
    name.to_lowercase().contains("todowrite")
}

pub(super) fn extract_plan_steps_from_todo(input: &Value) -> Option<Vec<PlanStep>> {
    let todos = input.array_at("todos")?;
    let steps = todos
        .iter()
        .filter(|todo| todo.is_object())
        .map(|todo| {
            let step = todo
                .str_at("content")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Task")
                .to_owned();
            let status = match todo.str_at("status") {
                Some("completed") => PlanStepStatus::Completed,
                Some("in_progress") => PlanStepStatus::InProgress,
                _ => PlanStepStatus::Pending,
            };
            PlanStep { step, status }
        })
        .collect();
    Some(steps)
}

pub(super) fn has_boolean_option(spec: &ModelSpec, id: &str) -> bool {
    spec.options
        .iter()
        .any(|o| matches!(o, OptionDescriptor::Boolean { id: oid, .. } if oid == id))
}

pub(super) fn resolve_claude_effort(spec: Option<&ModelSpec>, raw: Option<&str>) -> Option<String> {
    let spec = spec?;
    let (options, default_value) = spec.options.iter().find_map(|o| match o {
        OptionDescriptor::Select {
            id,
            options,
            default_value,
            ..
        } if id == crate::EFFORT_OPTION_ID => Some((options, default_value)),
        _ => None,
    })?;
    if let Some(raw) = raw
        && options.iter().any(|o| o.value == raw)
    {
        return Some(raw.to_owned());
    }
    default_value.clone()
}

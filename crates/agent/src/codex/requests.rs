use super::*;
use crate::AttachmentKind;
use crate::tool_output::value_strings as strings;

pub(super) fn approval_choices(
    method: &str,
    params: &Value,
) -> (Vec<ApprovalOption>, HashMap<String, Value>, Value) {
    if method == "item/permissions/requestApproval" {
        let mut permissions = params.get("permissions").cloned().unwrap_or(json!({}));
        if let Some(fields) = permissions.as_object_mut() {
            fields.retain(|_, value| !value.is_null());
        }
        let mut choices = Vec::new();
        let mut replies = HashMap::new();
        for (id, label, kind, permissions, scope) in [
            (
                "turn",
                "Grant for this turn",
                ApprovalOptionKind::AllowOnce,
                permissions.clone(),
                "turn",
            ),
            (
                "session",
                "Grant for this session",
                ApprovalOptionKind::AllowAlways,
                permissions,
                "session",
            ),
            (
                "decline",
                "Decline",
                ApprovalOptionKind::RejectOnce,
                json!({}),
                "turn",
            ),
        ] {
            choices.push(ApprovalOption::new(id, label, kind));
            replies.insert(id.into(), json!({"permissions":permissions, "scope":scope}));
        }
        return (choices, replies, json!({"permissions":{}, "scope":"turn"}));
    }
    let defaults = json!(["accept", "acceptForSession", "decline", "cancel"]);
    let decisions = params
        .array_at("availableDecisions")
        .unwrap_or(defaults.as_array().expect("decision array"));
    let mut options = Vec::new();
    let mut replies = HashMap::new();
    for (index, decision) in decisions.iter().enumerate() {
        let (id, label, kind) = match decision.as_str() {
            Some("accept") => (
                "accept".to_owned(),
                "Allow once",
                ApprovalOptionKind::AllowOnce,
            ),
            Some("acceptForSession") => (
                "acceptForSession".to_owned(),
                "Allow for this session",
                ApprovalOptionKind::AllowAlways,
            ),
            Some("decline") => (
                "decline".to_owned(),
                "Decline",
                ApprovalOptionKind::RejectOnce,
            ),
            Some("cancel") => continue,
            _ if decision.get("acceptWithExecpolicyAmendment").is_some() => (
                format!("decision:{index}"),
                "Allow and remember this command",
                ApprovalOptionKind::AllowAlways,
            ),
            _ if decision.get("applyNetworkPolicyAmendment").is_some() => {
                let deny = decision
                    .str_ptr("/applyNetworkPolicyAmendment/network_policy_amendment/action")
                    == Some("deny");
                (
                    format!("decision:{index}"),
                    if deny {
                        "Deny this host"
                    } else {
                        "Allow this host"
                    },
                    if deny {
                        ApprovalOptionKind::RejectAlways
                    } else {
                        ApprovalOptionKind::AllowAlways
                    },
                )
            }
            _ => continue,
        };
        options.push(ApprovalOption::new(id.clone(), label, kind));
        replies.insert(id, json!({"decision":decision}));
    }
    (options, replies, json!({"decision": "cancel"}))
}

pub(super) fn auto_review_action_summary(action: &Value) -> String {
    match action.str_at("type") {
        Some("command") => format!(
            "Command: {}",
            shell_script(&string_field(action, "command"))
        ),
        Some("execve") => {
            let mut command = vec![string_field(action, "program")];
            command.extend(strings(action.get("argv")));
            format!("Command: {}", command.join(" "))
        }
        Some("writeStdin") => format!(
            "Input to process {}: {}",
            string_field(action, "processId"),
            string_field(action, "stdin")
        ),
        Some("applyPatch") => format!("Patch files: {}", strings(action.get("files")).join(", ")),
        Some("networkAccess") => format!(
            "Network target: {} ({}:{} via {})",
            string_field(action, "target"),
            string_field(action, "host"),
            action.u64_at("port").unwrap_or_default(),
            string_field(action, "protocol")
        ),
        Some("mcpToolCall") => format!(
            "MCP tool: {}/{}",
            string_field(action, "server"),
            string_field(action, "toolName")
        ),
        Some("requestPermissions") => {
            let permissions = action.get("permissions").unwrap_or(&Value::Null);
            let mut requested = Vec::new();
            if let Some(enabled) = permissions
                .pointer("/network/enabled")
                .and_then(Value::as_bool)
            {
                requested.push(if enabled {
                    "network access".into()
                } else {
                    "no network access".into()
                });
            }
            if let Some(files) = permissions.get("fileSystem") {
                for (key, label) in [("read", "read"), ("write", "write")] {
                    let paths = strings(files.get(key));
                    if !paths.is_empty() {
                        requested.push(format!("{label}: {}", paths.join(", ")));
                    }
                }
                for entry in files.array_at("entries").into_iter().flatten() {
                    let path = entry.get("path").unwrap_or(&Value::Null);
                    let path = path
                        .get("path")
                        .or_else(|| path.get("pattern"))
                        .or_else(|| path.pointer("/value/kind"))
                        .and_then(Value::as_str)
                        .unwrap_or("configured path");
                    requested.push(format!("{}: {path}", string_field(entry, "access")));
                }
            }
            let reason = action
                .str_at("reason")
                .filter(|reason| !reason.is_empty())
                .map(|reason| format!(" ({reason})"))
                .unwrap_or_default();
            format!(
                "Requested permissions: {}{reason}",
                if requested.is_empty() {
                    "none specified".into()
                } else {
                    requested.join("; ")
                }
            )
        }
        _ => "Action under review".into(),
    }
}

pub(super) fn guardian_event(params: &Value) -> Option<Value> {
    if let Some(event) = params.get("event").filter(|event| event.is_object()) {
        return Some(event.clone());
    }
    let review = params.get("review")?;
    let id = params.get("reviewId")?.as_str()?;
    let action = params.get("action")?;
    Some(json!({
        "id":id, "turn_id":params.get("turnId"), "target_item_id":params.get("targetItemId"),
        "started_at_ms":params.get("startedAtMs"), "completed_at_ms":params.get("completedAtMs"),
        "status":snake_case(review.get("status")?.as_str()?), "risk_level":review.get("riskLevel"),
        "user_authorization":review.get("userAuthorization"), "rationale":review.get("rationale"),
        "decision_source":params.get("decisionSource"), "action":native_guardian_value(action),
    }))
}

pub(super) fn native_guardian_value(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, value)| {
                    let value = if matches!(key.as_str(), "type" | "source")
                        && let Some(value) = value.as_str()
                    {
                        json!(snake_case(value))
                    } else {
                        native_guardian_value(value)
                    };
                    (snake_case(key), value)
                })
                .collect(),
        ),
        Value::Array(values) => Value::Array(values.iter().map(native_guardian_value).collect()),
        _ => value.clone(),
    }
}

pub(super) fn snake_case(value: &str) -> String {
    let mut result = String::new();
    for c in value.chars() {
        if c.is_ascii_uppercase() {
            result.push('_');
            result.push(c.to_ascii_lowercase());
        } else {
            result.push(c);
        }
    }
    result
}

pub(super) fn input_text(text: &str, attachments: &[Attachment]) -> String {
    crate::fold_attachments(text, attachments, takes).0
}

fn takes(attachment: &Attachment) -> bool {
    match attachment.kind() {
        AttachmentKind::Image => true,
        AttachmentKind::Audio => attachment.source_path.is_some(),
        _ => false,
    }
}

pub(super) fn user_input(text: &str, attachments: &[Attachment]) -> Value {
    let (text, taken) = crate::fold_attachments(text, attachments, takes);
    let mut input = Vec::with_capacity(1 + taken.len());
    if !text.is_empty() || taken.is_empty() {
        input.push(json!({ "type": "text", "text": text, "text_elements": [] }));
    }
    for attachment in taken {
        input.push(match attachment.kind() {
            AttachmentKind::Audio => json!({
                "type": "localAudio",
                "path": attachment.source_path,
            }),
            _ => json!({
                "type": "image",
                "url": format!("data:{};base64,{}", attachment.media_type, attachment.data_base64),
            }),
        });
    }
    Value::Array(input)
}

pub(super) fn user_message_text(item: &Value) -> String {
    item.array_at("content")
        .into_iter()
        .flatten()
        .filter(|part| part.str_at("type") == Some("text"))
        .filter_map(|part| part.str_at("text"))
        .collect()
}

pub(super) fn pending_name(request: Option<&PendingRequest>) -> &'static str {
    match request {
        Some(PendingRequest::TurnStart { .. }) => "turn/start",
        Some(PendingRequest::BackgroundTerminalList) => "thread/backgroundTerminals/list",
        Some(PendingRequest::BackgroundTerminalStop { method }) => method,
        Some(PendingRequest::Interrupt) => "turn/interrupt",
        Some(PendingRequest::Steer { .. }) => "turn/steer",
        Some(PendingRequest::SubagentMetadata { .. }) => "thread/read",
        Some(PendingRequest::GuardianApproval { .. }) => "thread/approveGuardianDeniedAction",
        Some(PendingRequest::InjectItems) => "thread/inject_items",
        Some(PendingRequest::Revert { .. }) => "thread/revert",
        Some(PendingRequest::Compact) => "thread/compact/start",
        Some(PendingRequest::GoalChange) => "thread/goal",
        Some(PendingRequest::GoalSnapshot) => "thread/goal/get",
        Some(PendingRequest::AccountUsage(_)) => "account/rateLimits/read",
        Some(PendingRequest::SideQuestionTurn { .. }) => "thread/turns/list",
        Some(PendingRequest::SideQuestion(_)) => "thread/sample",
        None => "unknown",
    }
}

pub(super) fn request_id_string(id: &Value) -> String {
    id.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| id.to_string())
}

pub(super) fn parse_codex_user_input(params: &Value) -> Vec<UserInputQuestion> {
    params
        .array_at("questions")
        .into_iter()
        .flatten()
        .filter_map(|q| {
            let id = q.str_at("id").filter(|s| !s.is_empty())?;
            Some(UserInputQuestion {
                id: id.to_owned(),
                header: q.str_at("header").unwrap_or_default().to_owned(),
                question: q.str_at("question").unwrap_or_default().to_owned(),
                options: crate::tool_output::parse_user_input_options(q),
                multi_select: false,
                optional: false,
                prefill: None,
            })
        })
        .collect()
}

pub(super) const ASYNC_QUESTION_TOOL: &str = "request_user_input_async";

pub(super) fn has_async_questions(item: &Value) -> bool {
    item.array_at("questions")
        .is_some_and(|questions| !questions.is_empty())
}

pub(super) fn parse_codex_async_questions(
    message_id: &str,
    item: &Value,
) -> Vec<UserInputQuestion> {
    let questions = match item.array_at("questions") {
        Some(questions) => questions,
        None => return Vec::new(),
    };
    questions
        .iter()
        .enumerate()
        .filter_map(|(index, q)| {
            let title = q.str_at("title").map(str::trim).filter(|t| !t.is_empty())?;
            let options = crate::tool_output::value_strings(q.get("options"))
                .into_iter()
                .map(|label| label.trim().to_owned())
                .filter(|label| !label.is_empty())
                .map(crate::elicitation::plain_option)
                .collect();
            Some(UserInputQuestion {
                id: json!([ASYNC_QUESTION_TOOL, message_id, index]).to_string(),
                header: String::new(),
                question: title.to_owned(),
                options,
                multi_select: false,
                optional: false,
                prefill: None,
            })
        })
        .collect()
}

pub(super) fn async_question_reply(
    questions: &[UserInputQuestion],
    answers: &serde_json::Map<String, Value>,
) -> Option<(String, String)> {
    let mut replies = Vec::new();
    let mut display = Vec::new();
    for question in questions {
        let answer = crate::tool_output::value_strings(answers.get(&question.id)).join(", ");
        let answer = answer.trim();
        if answer.is_empty() {
            continue;
        }
        let title = question
            .question
            .chars()
            .take(512)
            .collect::<String>()
            .replace(['\n', '\r'], " ");
        replies.push(json!({
            "answer": answer,
            "question": title,
            "questionItemId": question.id,
        }));
        display.push(format!("> {title}\n\n{answer}"));
    }
    if replies.is_empty() {
        return None;
    }
    let wire = format!(
        "<send_user_message_question_reply>\n{}\n</send_user_message_question_reply>",
        Value::Array(replies)
    );
    Some((wire, display.join("\n\n")))
}

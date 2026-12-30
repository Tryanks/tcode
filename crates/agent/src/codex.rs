use crate::JsonValueExt as _;
use crate::{
    ApprovalPolicy, ApprovalReviewer, ForkPoint, LaterHistory, PermissionSandbox,
    PermissionSummary, RewindFailure, RewindFailureReason, RewindMode, Speed, approval_class,
};
use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::io::{BufRead, BufReader};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin};

use serde_json::{Value, json};
use smol::channel::{Receiver, Sender};

use crate::actor::{self, EventSenderExt as _, SessionActor, TransportOutcome};
use crate::process::{
    ChildInput, ChildOutput, ProcessTree, StderrTail, send_json as write_json, spawn_line_reader,
};
use crate::{
    AgentError, AgentEvent, ApprovalDecision, ApprovalKind, ApprovalOption, ApprovalOptionKind,
    ApprovalRequest, AskedQuestion, Attachment, ChangeCompleteness, DeltaKind, FileChange,
    FileChangeKind, Goal, GoalStatus, ItemContent, ItemStatus, LaunchEnv, ModelSpec,
    OptionDescriptor, OptionSelection, PlanStep, PlanStepStatus, ProviderCommand,
    ProviderCommandKind, ProviderKind, ResumeCursor, SelectOption, SessionCommand, SessionHandle,
    SessionOptions, ThreadItem, TokenUsage, ToolFamily, ToolOutput, TurnOptions, TurnStatus,
    UserInputDelivery, UserInputQuestion, file_changes_from_unified_diff, permission_control,
    selection_str,
};

mod items;
mod notifications;
mod requests;
mod server_requests;
mod subagents;
pub use items::*;
use requests::*;
mod developer_instructions;
mod model_windows;
pub(crate) mod plugins;
pub use developer_instructions::PREVIEW_BROWSER_INSTRUCTIONS;

const PERMISSIONS_OPTION_ID: &str = "permissions";

fn permission_params(value: &str, turn: bool) -> Result<Value, String> {
    let (sandbox, policy, reviewer) = match value {
        "ask" => ("workspace-write", "on-request", "user"),
        "auto_review" => ("workspace-write", "on-request", "auto_review"),
        "read_only" => ("read-only", "on-request", "user"),
        "full_access" => ("danger-full-access", "never", "user"),
        value
            if value
                .strip_prefix("profile:")
                .is_some_and(|id| !id.is_empty()) =>
        {
            return Ok(
                json!({"permissions": &value[8..], "approvalPolicy": "on-request", "approvalsReviewer": "user"}),
            );
        }
        _ => return Err(format!("unknown Codex permission value: {value}")),
    };
    let mut params = json!({"approvalPolicy": policy, "approvalsReviewer": reviewer});
    if turn {
        params["sandboxPolicy"] = match sandbox {
            "workspace-write" => {
                json!({"type":"workspaceWrite", "writableRoots":[], "networkAccess":false, "excludeTmpdirEnvVar":false, "excludeSlashTmp":false})
            }
            "read-only" => json!({"type":"readOnly", "networkAccess":false}),
            _ => json!({"type":"dangerFullAccess"}),
        };
    } else {
        params["sandbox"] = json!(sandbox);
    }
    Ok(params)
}

fn requested_permission(selections: &[OptionSelection]) -> String {
    selection_str(selections, "permissions").unwrap_or_else(|| "ask".into())
}

fn effective_permission(result: &Value) -> String {
    if let Some(id) = result
        .str_ptr("/activePermissionProfile/id")
        .filter(|id| !id.starts_with(':'))
    {
        return format!("profile:{id}");
    }
    let sandbox = result
        .get("sandboxPolicy")
        .or_else(|| result.get("sandbox"))
        .and_then(|sandbox| sandbox.str_at("type"));
    let policy = result.str_at("approvalPolicy");
    let reviewer = result.str_at("approvalsReviewer").unwrap_or("user");
    match (sandbox, policy, reviewer) {
        (Some("workspaceWrite"), Some("on-request"), "user") => "ask".into(),
        (Some("workspaceWrite"), Some("on-request"), "auto_review" | "guardian_subagent") => {
            "auto_review".into()
        }
        (Some("readOnly"), Some("on-request"), "user") => "read_only".into(),
        (Some("dangerFullAccess"), Some("never"), "user") => "full_access".into(),
        _ => format!(
            "effective:{}",
            json!({"approvalPolicy":result.get("approvalPolicy"), "approvalsReviewer":reviewer, "sandbox":result.get("sandboxPolicy").or_else(|| result.get("sandbox")), "activePermissionProfile":result.get("activePermissionProfile")})
        ),
    }
}

fn current_permission_option(effective: &str, settings: &Value) -> SelectOption {
    let sandbox = settings
        .get("sandboxPolicy")
        .or_else(|| settings.get("sandbox"))
        .and_then(|sandbox| sandbox.str_at("type"));
    let sandbox = match sandbox {
        Some("readOnly") => Some(PermissionSandbox::ReadOnly),
        Some("workspaceWrite") => Some(PermissionSandbox::WorkspaceWrite),
        Some("dangerFullAccess") => Some(PermissionSandbox::FullAccess),
        Some("externalSandbox") => Some(PermissionSandbox::External),
        _ => None,
    };
    let approval = match settings.get("approvalPolicy") {
        Some(Value::String(policy)) => match policy.as_str() {
            "on-request" => Some(ApprovalPolicy::OnRequest),
            "never" => Some(ApprovalPolicy::Never),
            "untrusted" => Some(ApprovalPolicy::Untrusted),
            _ => None,
        },
        Some(Value::Object(policy)) if policy.contains_key("granular") => {
            Some(ApprovalPolicy::Granular)
        }
        _ => None,
    };
    let reviewer = match settings.str_at("approvalsReviewer") {
        Some("auto_review" | "guardian_subagent") => Some(ApprovalReviewer::AutoReview),
        Some("user") | None => Some(ApprovalReviewer::User),
        _ => None,
    };
    let profile = settings
        .str_ptr("/activePermissionProfile/id")
        .or_else(|| effective.strip_prefix("profile:"));
    SelectOption {
        unavailable: Some("Inherited permission configuration".into()),
        summary: Some(PermissionSummary {
            profile: profile.map(str::to_owned),
            sandbox,
            approval,
            reviewer,
        }),
        approval: approval_class(ProviderKind::Codex, PERMISSIONS_OPTION_ID, effective),
        ..SelectOption::new(effective, profile.unwrap_or("Current permissions"))
    }
}

fn permission_descriptor(
    profiles: &[Value],
    effective: &str,
    settings: &Value,
) -> OptionDescriptor {
    let mut descriptor = permission_control(ProviderKind::Codex).expect("Codex permission control");
    let OptionDescriptor::Select { options, .. } = &mut descriptor else {
        unreachable!()
    };
    for profile in profiles {
        let Some(id) = profile.str_at("id") else {
            continue;
        };
        if id.starts_with(':') {
            if profile.bool_at("allowed") == Some(false) {
                for option in options.iter_mut().filter(|option| match id {
                    ":workspace" => matches!(option.value.as_str(), "ask" | "auto_review"),
                    ":read-only" => option.value == "read_only",
                    ":danger-full-access" => option.value == "full_access",
                    _ => false,
                }) {
                    option.unavailable = Some("Not allowed by your configuration".into());
                }
            }
            continue;
        }
        let value = format!("profile:{id}");
        if options.iter().any(|option| option.value == value) {
            continue;
        }
        let approval = approval_class(ProviderKind::Codex, PERMISSIONS_OPTION_ID, &value);
        options.push(SelectOption {
            description: profile.non_empty_owned("description"),
            unavailable: (profile.bool_at("allowed") == Some(false))
                .then(|| "Not allowed by your configuration".into()),
            approval,
            ..SelectOption::new(value, id)
        });
    }
    if !options.iter().any(|option| option.value == effective) {
        options.push(current_permission_option(effective, settings));
    }
    descriptor
}

pub async fn start(opts: SessionOptions) -> Result<SessionHandle, AgentError> {
    crate::spawn_session(
        ProviderKind::Codex,
        opts,
        run_actor,
        "codex actor exited before reporting startup status",
    )
    .await
}

const SQLITE_RACE: &str = "failed to initialize sqlite state runtime";
const SQLITE_RACE_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(500);

pub(super) struct RpcClient {
    child: Option<ProcessTree<Child>>,
    stdin: Option<BufWriter<ChildStdin>>,
    lines: Receiver<ChildOutput>,
    stderr_tail: StderrTail,
    next_id: i64,
}

impl RpcClient {
    async fn start(
        binary_path: Option<&Path>,
        launch_env: &LaunchEnv,
        processes: Option<&crate::SessionProcesses>,
        retry_sqlite_race: bool,
    ) -> Result<Self, AgentError> {
        match Self::start_once(binary_path, launch_env, processes).await {
            Err(AgentError::Protocol(message))
                if retry_sqlite_race && message.contains(SQLITE_RACE) =>
            {
                log::warn!("codex app-server lost the first-start sqlite race; retrying once");
                smol::Timer::after(SQLITE_RACE_RETRY_DELAY).await;
                Self::start_once(binary_path, launch_env, processes).await
            }
            started => started,
        }
    }

    async fn start_once(
        binary_path: Option<&Path>,
        launch_env: &LaunchEnv,
        processes: Option<&crate::SessionProcesses>,
    ) -> Result<Self, AgentError> {
        let (child, stdin, lines, stderr_tail) = spawn_server(binary_path, &[], launch_env)?;
        let child = match processes {
            Some(processes) => processes.hold(child),
            None => child,
        };
        let mut client = Self {
            child: Some(child),
            stdin: Some(stdin),
            lines,
            stderr_tail,
            next_id: 2,
        };
        let stdin = client.stdin.as_mut().expect("the server has not stopped");
        match initialize(stdin, &client.lines).await {
            Ok(()) => Ok(client),
            Err(error) => client.close(Err(error)).await,
        }
    }

    pub(super) async fn request(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Value, AgentError> {
        self.requests(vec![(method, params)])
            .await?
            .pop()
            .expect("one reply per request")
    }

    pub(super) async fn requests(
        &mut self,
        batch: Vec<(&str, Value)>,
    ) -> Result<Vec<Result<Value, AgentError>>, AgentError> {
        let first = self.next_id;
        let stdin = self.stdin.as_mut().expect("the server has not stopped");
        for (method, params) in &batch {
            send_json(
                stdin,
                &json!({ "id": self.next_id, "method": method, "params": params }),
            )?;
            self.next_id += 1;
        }
        let mut replies: Vec<Option<Result<Value, AgentError>>> =
            batch.iter().map(|_| None).collect();
        let mut pending = replies.len();
        while pending > 0 {
            let line = match self.lines.recv().await {
                Ok(ChildOutput::Line(line)) => line,
                Ok(ChildOutput::Eof) | Err(_) => {
                    return Err(AgentError::Protocol(EXITED_BEFORE_ANSWERING.into()));
                }
                Ok(ChildOutput::Error(error)) => return Err(AgentError::Protocol(error)),
            };
            let value: Value = serde_json::from_str(&line).map_err(|error| {
                AgentError::Protocol(format!("invalid JSON from codex: {error}: {line}"))
            })?;
            if value.get("method").is_some() {
                continue;
            }
            let Some(slot) = value
                .i64_at("id")
                .and_then(|id| usize::try_from(id - first).ok())
                .and_then(|index| replies.get_mut(index))
                .filter(|slot| slot.is_none())
            else {
                continue;
            };
            *slot = Some(match value.get("error") {
                Some(error) => Err(AgentError::Provider(describe_rpc_error(error))),
                None => value.get("result").cloned().ok_or_else(|| {
                    AgentError::Protocol(format!("response omitted result: {line}"))
                }),
            });
            pending -= 1;
        }
        Ok(replies.into_iter().flatten().collect())
    }

    async fn close<T>(mut self, result: Result<T, AgentError>) -> Result<T, AgentError> {
        match (self.child.take(), self.stdin.take(), result) {
            (Some(child), Some(stdin), Err(error)) => {
                let (mut child, exit) = exit_status_once_gone(child, &error).await;
                stop_child(&mut child, stdin);
                Err(enrich_startup_error(error, exit, &mut self.stderr_tail))
            }
            (Some(mut child), Some(stdin), other) => {
                stop_child(&mut child, stdin);
                other
            }
            (_, _, other) => other,
        }
    }
}

impl Drop for RpcClient {
    fn drop(&mut self) {
        if let (Some(mut child), Some(stdin)) = (self.child.take(), self.stdin.take()) {
            stop_child(&mut child, stdin);
        }
    }
}

pub(super) async fn with_rpc<T>(
    binary_path: Option<&Path>,
    launch_env: &LaunchEnv,
    processes: Option<&crate::SessionProcesses>,
    retry_sqlite_race: bool,
    work: impl AsyncFnOnce(&mut RpcClient) -> Result<T, AgentError>,
) -> Result<T, AgentError> {
    let mut client =
        RpcClient::start(binary_path, launch_env, processes, retry_sqlite_race).await?;
    let result = work(&mut client).await;
    client.close(result).await
}

pub async fn list_models(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
    read_usage: bool,
    processes: &crate::SessionProcesses,
) -> Result<(Vec<ModelSpec>, Option<Result<Value, AgentError>>), AgentError> {
    with_rpc(
        binary_path.as_deref(),
        &launch_env,
        Some(processes),
        false,
        async |client| {
            let stdin = client.stdin.as_mut().expect("the server has not stopped");
            let entries = list_models_raw(
                stdin,
                &client.lines,
                &mut client.next_id,
                false,
                &mut Vec::new(),
            )
            .await?;
            let usage = match read_usage {
                true => Some(client.request("account/rateLimits/read", json!({})).await),
                false => None,
            };
            Ok((map_models(&entries, &launch_env), usage))
        },
    )
    .await
}

pub async fn read_rate_limits(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
) -> Result<Value, AgentError> {
    with_rpc(
        binary_path.as_deref(),
        &launch_env,
        None,
        false,
        async |client| client.request("account/rateLimits/read", json!({})).await,
    )
    .await
}

pub async fn redeem_reset_credit(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
    idempotency_key: String,
) -> Result<Value, AgentError> {
    with_rpc(
        binary_path.as_deref(),
        &launch_env,
        None,
        false,
        async |client| {
            client
                .request(
                    "account/rateLimitResetCredit/consume",
                    json!({ "idempotencyKey": idempotency_key }),
                )
                .await
        },
    )
    .await
}

async fn initialize(
    stdin: &mut impl Write,
    lines: &Receiver<ChildOutput>,
) -> Result<(), AgentError> {
    send_json(
        stdin,
        &json!({
            "id": 1,
            "method": "initialize",
            "params": {
                "clientInfo": { "name": "tcode", "title": "Tcode", "version": env!("CARGO_PKG_VERSION") },
                "capabilities": { "experimentalApi": true }
            }
        }),
    )?;
    wait_for_response(lines, 1).await?;
    send_json(stdin, &json!({ "method": "initialized" }))
}

const INHERITED_CONFIG: [&str; 4] = ["config.toml", "AGENTS.md", "prompts", "skills"];

pub fn inherit_config(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut ancestors = std::collections::HashSet::new();
    INHERITED_CONFIG.iter().try_for_each(|name| {
        crate::claude::copy_resolved(&from.join(name), &to.join(name), &mut ancestors)
    })
}

pub fn home_dir(launch_env: &LaunchEnv) -> Option<PathBuf> {
    launch_env.config_dir(ProviderKind::Codex, "CODEX_HOME", ".codex")
}

fn map_models(entries: &[Value], launch_env: &LaunchEnv) -> Vec<ModelSpec> {
    let windows = home_dir(launch_env)
        .map(|home| model_windows::read(&home))
        .unwrap_or_default();
    entries
        .iter()
        .filter_map(|model| {
            let slug = model.str_at("model");
            map_model(model, slug.and_then(|slug| windows.get(slug)))
        })
        .collect()
}

async fn paginate_data(
    stdin: &mut impl Write,
    lines: &Receiver<ChildOutput>,
    next_id: &mut i64,
    method: &str,
    mut base_params: Value,
    said: &mut Vec<String>,
) -> Result<Vec<Value>, AgentError> {
    let mut entries = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        if let Some(cursor) = &cursor {
            base_params["cursor"] = json!(cursor);
        }
        let id = *next_id;
        *next_id += 1;
        send_json(
            stdin,
            &json!({ "id": id, "method": method, "params": base_params }),
        )?;
        let response = wait_for_answer(lines, id, said).await?;
        if let Some(data) = response.array_at("data") {
            entries.extend(data.iter().cloned());
        }
        cursor = response
            .str_at("nextCursor")
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if cursor.is_none() {
            return Ok(entries);
        }
    }
}

async fn list_models_raw(
    stdin: &mut impl Write,
    lines: &Receiver<ChildOutput>,
    next_id: &mut i64,
    include_hidden: bool,
    said: &mut Vec<String>,
) -> Result<Vec<Value>, AgentError> {
    let params = if include_hidden {
        json!({ "includeHidden": true })
    } else {
        json!({})
    };
    paginate_data(stdin, lines, next_id, "model/list", params, said).await
}

fn map_model(model: &Value, windows: Option<&model_windows::ModelWindows>) -> Option<ModelSpec> {
    if model.flag("hidden") {
        return None;
    }
    let id = model.str_at("model")?.to_owned();
    let display_name = codex_display_name(model.str_at("displayName").unwrap_or(&id));
    let is_default = model.flag("isDefault");

    let mut options = Vec::new();

    if let Some(efforts) = model.array_at("supportedReasoningEfforts") {
        let select_options: Vec<SelectOption> = efforts
            .iter()
            .filter_map(|entry| {
                let value = entry.str_at("reasoningEffort")?.to_owned();
                let label = reasoning_effort_label(&value);
                let description = entry
                    .str_at("description")
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                Some(SelectOption {
                    description,
                    ..SelectOption::new(value, label)
                })
            })
            .collect();
        if !select_options.is_empty() {
            let default_value = model.str_at("defaultReasoningEffort").map(str::to_owned);
            options.push(
                OptionDescriptor::select(crate::EFFORT_OPTION_ID, "Reasoning", select_options)
                    .with_role(crate::OptionRole::Effort)
                    .with_default(default_value),
            );
        }
    }

    let tiers = service_tiers(model);
    if !tiers.is_empty() {
        let default_value = model
            .str_at("defaultServiceTier")
            .filter(|d| tiers.iter().any(|t| t.value == *d))
            .map(str::to_owned)
            .unwrap_or_else(|| "default".into());
        let mut select_options = Vec::with_capacity(tiers.len() + 1);
        select_options.push(SelectOption::new("default", "Standard"));
        select_options.extend(tiers);
        options.push(
            OptionDescriptor::select("serviceTier", "Service Tier", select_options)
                .with_role(crate::OptionRole::Speed)
                .with_default(Some(default_value)),
        );
    }
    options.push(context_window_descriptor(windows));

    Some(ModelSpec {
        id,
        display_name,
        is_default,
        options,
        hears: model
            .array_at("inputModalities")
            .is_some_and(|modalities| modalities.iter().any(|modality| modality == "audio")),
    })
}

fn context_window_descriptor(windows: Option<&model_windows::ModelWindows>) -> OptionDescriptor {
    let preset = |tokens: u64| {
        let label = crate::context_window::format(tokens);
        SelectOption::new(label.to_ascii_lowercase(), label)
    };
    let (options, default_value) = match windows {
        Some(windows) => {
            let mut options = vec![preset(windows.native)];
            if windows.largest > windows.native {
                options.push(preset(windows.largest));
            }
            let default_value = Some(options[0].value.clone());
            (options, default_value)
        }
        None => (Vec::new(), None),
    };
    OptionDescriptor::select(crate::context_window::OPTION_ID, "Context Window", options)
        .with_role(crate::OptionRole::ContextWindow)
        .with_default(default_value)
}

fn service_tiers(model: &Value) -> Vec<SelectOption> {
    if let Some(tiers) = model.array_at("serviceTiers")
        && !tiers.is_empty()
    {
        return tiers
            .iter()
            .filter_map(|tier| {
                let value = tier.str_at("id")?.to_owned();
                let label = tier.str_at("name").unwrap_or(&value).to_owned();
                let description = tier
                    .str_at("description")
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                Some(SelectOption {
                    speed: tier_speed(&value, &label),
                    description,
                    ..SelectOption::new(value, label)
                })
            })
            .collect();
    }
    Vec::new()
}

fn tier_speed(id: &str, name: &str) -> Option<Speed> {
    let name = name.trim().to_ascii_lowercase();
    if matches!(id, "priority" | "fast") || name == "fast" {
        Some(Speed::Fast)
    } else if id == "ultrafast" || name == "ultrafast" {
        Some(Speed::Ultrafast)
    } else {
        None
    }
}

fn codex_display_name(raw: &str) -> String {
    let base = if raw.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("gpt")) {
        format!("GPT{}", &raw[3..])
    } else {
        raw.to_owned()
    };
    let mut out = String::with_capacity(base.len());
    let mut after_hyphen = false;
    for c in base.chars() {
        if after_hyphen && c.is_ascii_lowercase() {
            out.push(c.to_ascii_uppercase());
        } else {
            out.push(c);
        }
        after_hyphen = c == '-';
    }
    out
}

fn reasoning_effort_label(effort: &str) -> String {
    match effort {
        "none" => "None",
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra High",
        "max" => "Max",
        "ultra" => "Ultra",
        other => return other.to_owned(),
    }
    .to_owned()
}

fn codex_effort(selections: &[OptionSelection]) -> Option<String> {
    selection_str(selections, crate::EFFORT_OPTION_ID)
}

#[derive(Default)]
struct ModelEfforts {
    models: HashMap<String, (Vec<String>, String)>,
    default_model: Option<String>,
}

impl ModelEfforts {
    fn from_list(entries: &[Value]) -> Self {
        let mut efforts = Self::default();
        for entry in entries {
            let (Some(slug), Some(default)) = (
                entry.str_at("model"),
                entry.str_at("defaultReasoningEffort"),
            ) else {
                continue;
            };
            let supported = entry
                .array_at("supportedReasoningEfforts")
                .into_iter()
                .flatten()
                .filter_map(|option| option.str_at("reasoningEffort"))
                .map(str::to_owned)
                .collect();
            if entry.flag("isDefault") {
                efforts.default_model = Some(slug.to_owned());
            }
            efforts
                .models
                .insert(slug.to_owned(), (supported, default.to_owned()));
        }
        efforts
    }

    fn resolve(&self, model: &str, chosen: Option<&str>) -> String {
        match self.models.get(model) {
            Some((supported, default)) => chosen
                .filter(|chosen| supported.iter().any(|effort| effort == chosen))
                .unwrap_or(default)
                .to_owned(),
            None => chosen
                .map(str::to_owned)
                .or_else(|| {
                    let default_model = self.default_model.as_ref()?;
                    Some(self.models.get(default_model)?.1.clone())
                })
                .unwrap_or_else(|| "medium".to_owned()),
        }
    }
}

fn codex_service_tier(selections: &[OptionSelection]) -> Option<String> {
    selection_str(selections, "serviceTier")
}

fn thread_config(selections: &[OptionSelection]) -> Option<Value> {
    let window = crate::context_window::selected(&[], selections)?;
    Some(json!({ "model_context_window": window }))
}

const BACKGROUND_TERMINAL_TURN_END_READ: std::time::Duration = std::time::Duration::from_secs(1);
const BACKGROUND_TERMINAL_READ_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

enum PendingRequest {
    Revert {
        checkpoint_id: String,
    },
    TurnStart {
        permission: String,
        settings: Option<Value>,
        moved_to: Option<PathBuf>,
    },
    Interrupt,
    Steer {
        request_id: String,
        text: String,
    },
    SubagentMetadata {
        parent_id: String,
    },
    GuardianApproval {
        request_id: String,
        decision: ApprovalDecision,
    },
    Compact,
    GoalChange,
    GoalSnapshot,
    AccountUsage(Sender<Result<Value, String>>),
    SideQuestionTurn {
        question: String,
        reply: Sender<Result<crate::SideAnswer, String>>,
    },
    SideQuestion(Sender<Result<crate::SideAnswer, String>>),
    BackgroundTerminalList,
    BackgroundTerminalStop {
        method: &'static str,
    },
}

struct PendingApproval {
    rpc_id: Value,
    replies: HashMap<String, Value>,
    cancel_reply: Value,
    cancel_interrupt: Option<Value>,
    item_id: Option<String>,
}

struct PendingElicitation {
    rpc_id: Value,
    questions: Vec<UserInputQuestion>,
    fields: Vec<crate::elicitation::FormField>,
}

struct Actor {
    clock: crate::Clock,
    child: ProcessTree<Child>,
    stderr_tail: StderrTail,
    stdin: ChildInput<BufWriter<ChildStdin>>,
    lines: Receiver<ChildOutput>,
    events: Sender<AgentEvent>,
    thread_id: String,
    cwd: PathBuf,
    model: String,
    default_model: String,
    effort: Option<String>,
    config_effort: Option<String>,
    model_efforts: ModelEfforts,
    service_tier: Option<String>,
    thread_config: Option<Value>,
    requested_permission: String,
    effective_permission: String,
    permission_descriptor: OptionDescriptor,
    next_id: i64,
    pending_requests: HashMap<i64, PendingRequest>,
    approvals: HashMap<String, PendingApproval>,
    guardian_denials: HashMap<String, Value>,
    user_inputs: HashMap<String, Value>,
    elicitations: HashMap<String, PendingElicitation>,
    async_questions: Option<(String, Vec<UserInputQuestion>)>,
    items: HashMap<String, ThreadItem>,
    subagents: HashMap<String, CodexSubagent>,
    backgrounded_subagents: HashSet<String>,
    background_terminals: Vec<crate::BackgroundTask>,
    stopped_commands: HashSet<String>,
    terminal_input: HashMap<String, String>,
    background_terminal_read: Option<std::time::Instant>,
    subagent_parent_by_thread: HashMap<String, String>,
    seen_subagent_activities: HashSet<String>,
    usage_by_turn: HashMap<String, TokenUsage>,
    active_turn: Option<String>,
    retry: Option<crate::TurnRetry>,
    rate_limits: Value,
    last_turn_options: Option<TurnOptions>,
    interrupted: bool,
    pending_steers: Vec<(String, String)>,
    moved_to: Option<PathBuf>,
    instructions: Option<String>,
    continuing: bool,
    continuations: HashSet<String>,
    config_warnings: HashSet<String>,
}

#[derive(Debug, Clone)]
struct CodexSubagent {
    agent_type: String,
    description: String,
    model: Option<String>,
    effort: Option<String>,
}

async fn run_actor(
    opts: SessionOptions,
    commands: Receiver<SessionCommand>,
    events: Sender<AgentEvent>,
    ready: Sender<Result<(), AgentError>>,
) {
    let mut extra_args = mcp_args(&opts.mcp_servers);
    extra_args.extend(opts.extra_args.iter().cloned());
    let (child, mut stdin, lines, mut stderr_tail) =
        match spawn_server(opts.binary_path.as_deref(), &extra_args, &opts.launch_env) {
            Ok((child, stdin, lines, tail)) => (opts.processes.hold(child), stdin, lines, tail),
            Err(err) => {
                let _ = ready.send(Err(err)).await;
                return;
            }
        };

    let startup = initialize_and_open_thread(&opts, &mut stdin, &lines).await;
    let OpenedThread {
        thread_id,
        unrevertable,
        model,
        default_model,
        config_effort,
        service_tier: reported_tier,
        model_efforts,
        models,
        next_id,
        provider_commands,
        permission_descriptor,
        effective_permission,
        warnings,
        said,
    } = match startup {
        Ok(value) => value,
        Err(err) => {
            let (mut child, status) = exit_status_once_gone(child, &err).await;
            stop_child(&mut child, stdin);
            let err = enrich_startup_error(err, status, &mut stderr_tail);
            let _ = ready.send(Err(err)).await;
            return;
        }
    };

    let mut actor = Actor {
        clock: opts.clock.clone(),
        child,
        stderr_tail,
        stdin: ChildInput::new(stdin),
        lines,
        events,
        thread_id: thread_id.clone(),
        cwd: opts.cwd.clone(),
        model: model.clone(),
        default_model,
        effort: codex_effort(&opts.option_selections),
        config_effort,
        model_efforts,
        service_tier: codex_service_tier(&opts.option_selections),
        thread_config: thread_config(&opts.option_selections),
        requested_permission: requested_permission(&opts.option_selections),
        effective_permission,
        permission_descriptor,
        next_id,
        pending_requests: HashMap::new(),
        approvals: HashMap::new(),
        guardian_denials: HashMap::new(),
        user_inputs: HashMap::new(),
        elicitations: HashMap::new(),
        async_questions: None,
        items: HashMap::new(),
        subagents: HashMap::new(),
        backgrounded_subagents: HashSet::new(),
        background_terminals: Vec::new(),
        stopped_commands: HashSet::new(),
        terminal_input: HashMap::new(),
        background_terminal_read: None,
        subagent_parent_by_thread: HashMap::new(),
        seen_subagent_activities: HashSet::new(),
        usage_by_turn: HashMap::new(),
        active_turn: None,
        retry: None,
        rate_limits: Value::Null,
        last_turn_options: None,
        interrupted: false,
        pending_steers: Vec::new(),
        moved_to: None,
        instructions: opts.instructions.clone(),
        continuing: false,
        continuations: HashSet::new(),
        config_warnings: HashSet::new(),
    };

    let started = AgentEvent::SessionStarted {
        provider_session_id: thread_id.clone(),
        resume: ResumeCursor(json!({ "thread_id": thread_id })),
        model: Some(model),
    };
    if actor.events.send(started).await.is_err() {
        let _ = ready
            .send(Err(AgentError::Protocol("event channel closed".into())))
            .await;
        stop_child(&mut actor.child, actor.stdin);
        return;
    }
    actor
        .events
        .emit(AgentEvent::RewindAvailability {
            unavailable: unrevertable,
        })
        .await;
    actor.emit_permissions(None).await;
    let (model, effort) = (actor.model.clone(), actor.config_effort.clone());
    actor
        .emit_model_settings(&model, effort.as_deref(), reported_tier.as_deref())
        .await;
    actor
        .events
        .emit(AgentEvent::ProviderCommands {
            commands: provider_commands,
        })
        .await;
    if let Some(models) = models {
        actor
            .events
            .emit(AgentEvent::ProviderModels { models })
            .await;
    }
    for message in warnings {
        actor.events.emit(AgentEvent::Warning { message }).await;
    }
    for line in said {
        actor.handle_line(&line).await;
    }
    let thread = json!({ "threadId": actor.thread_id });
    if let Err(err) = actor.request("thread/goal/get", thread, PendingRequest::GoalSnapshot) {
        log::debug!("Codex thread/goal/get not sent: {err}");
    }
    if ready.send(Ok(())).await.is_err() {
        stop_child(&mut actor.child, actor.stdin);
        return;
    }

    actor::run(actor, &commands).await;
}

impl SessionActor for Actor {
    type TransportItem = ChildOutput;

    fn transport(&self) -> &Receiver<Self::TransportItem> {
        &self.lines
    }

    fn events(&self) -> &Sender<AgentEvent> {
        &self.events
    }

    fn clock(&self) -> &crate::Clock {
        &self.clock
    }

    fn command_failure_reason(&self) -> &'static str {
        "protocol write failed"
    }

    async fn handle_command(&mut self, command: SessionCommand) -> Result<(), String> {
        match command {
            SessionCommand::SendTurn {
                delivery_id,
                text,
                options,
                attachments,
            } => {
                self.retry = None;
                self.last_turn_options = options.clone();
                self.interrupted = false;
                let params = self.build_turn_params(&text, options.as_ref(), &attachments);
                self.request(
                    "turn/start",
                    params,
                    PendingRequest::TurnStart {
                        permission: self.requested_permission.clone(),
                        settings: None,
                        moved_to: self.moved_to.clone(),
                    },
                )?;
                self.events
                    .emit(AgentEvent::TurnAccepted { delivery_id })
                    .await;
                Ok(())
            }
            SessionCommand::RetryTurn { turn_id } => {
                if self
                    .retry
                    .as_ref()
                    .is_some_and(|retry| retry.turn_id == turn_id)
                {
                    self.retry_turn()?;
                }
                Ok(())
            }
            SessionCommand::Interrupt => {
                self.interrupted = true;
                if self.retry.is_some()
                    && !self
                        .pending_requests
                        .values()
                        .any(|request| matches!(request, PendingRequest::TurnStart { .. }))
                {
                    self.clear_retry().await;
                    return Ok(());
                }
                if self.active_turn.is_none()
                    && self
                        .pending_requests
                        .values()
                        .any(|request| matches!(request, PendingRequest::TurnStart { .. }))
                {
                    return Ok(());
                }
                let Some(turn_id) = self.active_turn.clone() else {
                    self.events
                        .warn("cannot interrupt: no active Codex turn")
                        .await;
                    return Ok(());
                };
                self.request(
                    "turn/interrupt",
                    json!({"threadId":self.thread_id,"turnId":turn_id}),
                    PendingRequest::Interrupt,
                )
            }
            SessionCommand::RespondApproval {
                request_id,
                decision,
            } => {
                if let Some(params) = self.guardian_denials.get(&request_id).cloned() {
                    match &decision {
                        ApprovalDecision::Option(id)
                            if id == "thread/approveGuardianDeniedAction" =>
                        {
                            self.request(
                                "thread/approveGuardianDeniedAction",
                                params,
                                PendingRequest::GuardianApproval {
                                    request_id,
                                    decision,
                                },
                            )?;
                        }
                        ApprovalDecision::Cancel => {
                            self.guardian_denials.remove(&request_id);
                            self.events
                                .emit(AgentEvent::ApprovalResolved {
                                    request_id,
                                    decision,
                                })
                                .await;
                            if let (Some(thread_id), Some(turn_id)) =
                                (params.str_at("threadId"), params.str_ptr("/event/turn_id"))
                            {
                                self.request(
                                    "turn/interrupt",
                                    json!({"threadId":thread_id,"turnId":turn_id}),
                                    PendingRequest::Interrupt,
                                )?;
                            }
                        }
                        _ => return Err("unknown Codex guardian approval option".into()),
                    }
                    return Ok(());
                }
                let Some(pending) = self.approvals.get(&request_id) else {
                    self.events
                        .warn(format!("unknown Codex approval request id: {request_id}"))
                        .await;
                    return Ok(());
                };
                let result = match &decision {
                    ApprovalDecision::Cancel => pending.cancel_reply.clone(),
                    ApprovalDecision::Feedback(_) => pending
                        .replies
                        .get("decline")
                        .cloned()
                        .unwrap_or_else(|| pending.cancel_reply.clone()),
                    ApprovalDecision::Option(id) => pending
                        .replies
                        .get(id)
                        .cloned()
                        .ok_or_else(|| format!("unknown Codex approval option: {id}"))?,
                };
                let interrupt = if decision == ApprovalDecision::Cancel {
                    pending.cancel_interrupt.clone()
                } else {
                    None
                };
                send_json(
                    &mut self.stdin,
                    &json!({ "id": pending.rpc_id, "result": result }),
                )
                .map_err(|e| e.to_string())?;
                self.approvals.remove(&request_id);
                self.events
                    .emit(AgentEvent::ApprovalResolved {
                        request_id,
                        decision,
                    })
                    .await;
                if let Some(params) = interrupt {
                    self.request("turn/interrupt", params, PendingRequest::Interrupt)?;
                }
                Ok(())
            }
            SessionCommand::RespondUserInput {
                request_id,
                answers,
            } => {
                if let Some(json_rpc_id) = self.user_inputs.remove(&request_id) {
                    let mut wire_answers = serde_json::Map::new();
                    for (qid, value) in &answers {
                        wire_answers.insert(
                            qid.clone(),
                            json!({ "answers": crate::tool_output::value_strings(Some(value)) }),
                        );
                    }
                    send_json(
                        &mut self.stdin,
                        &json!({ "id": json_rpc_id, "result": { "answers": wire_answers } }),
                    )
                    .map_err(|e| e.to_string())?;
                } else if let Some(pending) = self.elicitations.get_mut(&request_id) {
                    let result =
                        match crate::elicitation::encode_codex_result(&pending.fields, &answers) {
                            Ok(result) => result,
                            Err(unusable) => {
                                for question in &mut pending.questions {
                                    question.prefill = answers
                                        .get(&question.id)
                                        .and_then(Value::as_str)
                                        .map(str::to_owned);
                                }
                                let headers: Vec<&str> = pending
                                    .questions
                                    .iter()
                                    .filter(|question| unusable.contains(&question.id))
                                    .map(|question| question.header.as_str())
                                    .collect();
                                let questions = pending.questions.clone();
                                self.events
                                    .warn(format!(
                                        "Check these answers and try again: {}",
                                        headers.join(", ")
                                    ))
                                    .await;
                                self.events
                                    .emit(AgentEvent::UserInputRequested {
                                        request_id,
                                        parent_item_id: None,
                                        questions,
                                        delivery: UserInputDelivery::Blocking,
                                    })
                                    .await;
                                return Ok(());
                            }
                        };
                    let rpc_id = pending.rpc_id.clone();
                    self.elicitations.remove(&request_id);
                    send_json(&mut self.stdin, &json!({ "id": rpc_id, "result": result }))
                        .map_err(|e| e.to_string())?;
                } else if self
                    .async_questions
                    .as_ref()
                    .is_some_and(|(id, _)| *id == request_id)
                {
                    let (_, questions) = self.async_questions.take().unwrap_or_default();
                    self.steer_async_question_reply(&request_id, &questions, &answers)
                        .await?;
                } else {
                    self.events
                        .warn(format!("unknown Codex user-input request id: {request_id}"))
                        .await;
                    return Ok(());
                }
                self.events
                    .emit(AgentEvent::UserInputResolved {
                        request_id,
                        answers,
                    })
                    .await;
                Ok(())
            }
            SessionCommand::ApplySettings {
                model,
                option_selections,
            } => {
                let applied = thread_config(&option_selections) == self.thread_config;
                if applied {
                    self.model = model.unwrap_or_else(|| self.default_model.clone());
                    self.effort = codex_effort(&option_selections);
                    self.service_tier = codex_service_tier(&option_selections);
                }
                self.events
                    .emit(AgentEvent::SettingsApplied { applied })
                    .await;
                Ok(())
            }
            SessionCommand::StopBackgroundTask { task_id } => {
                let stopped = self
                    .background_terminals
                    .iter()
                    .filter(|task| task_id.as_ref().is_none_or(|id| *id == task.id))
                    .filter_map(|task| task.item_id.clone());
                self.stopped_commands.extend(stopped);
                let thread_id = self.thread_id.clone();
                let (method, params) = match task_id {
                    Some(process_id) => (
                        "thread/backgroundTerminals/terminate",
                        json!({ "threadId": thread_id, "processId": process_id }),
                    ),
                    None => (
                        "thread/backgroundTerminals/clean",
                        json!({ "threadId": thread_id }),
                    ),
                };
                self.request(
                    method,
                    params,
                    PendingRequest::BackgroundTerminalStop { method },
                )
            }
            SessionCommand::SetOption { id, value } => {
                if id == "permissions" {
                    let value = value.as_str().ok_or("Codex permissions must be a string")?;
                    permission_params(value, true)?;
                    self.requested_permission = value.into();
                } else if id == crate::EFFORT_OPTION_ID {
                    self.effort = value.as_str().map(str::to_owned);
                } else if id == "serviceTier" {
                    self.service_tier = value.as_str().map(str::to_owned);
                }
                Ok(())
            }
            SessionCommand::Steer {
                request_id,
                text,
                attachments,
            } => {
                let Some(turn_id) = self.active_turn.clone() else {
                    self.events
                        .emit(AgentEvent::SteerRejected { request_id })
                        .await;
                    return Ok(());
                };
                let thread_id = self.thread_id.clone();
                self.request(
                    "turn/steer",
                    json!({
                        "threadId": thread_id,
                        "expectedTurnId": turn_id,
                        "input": user_input(&text, &attachments),
                    }),
                    PendingRequest::Steer {
                        request_id,
                        text: requests::input_text(&text, &attachments),
                    },
                )
            }
            SessionCommand::Rewind {
                checkpoint_id,
                mode: RewindMode::Conversation,
                ..
            } => {
                let params = json!({
                    "threadId": self.thread_id,
                    "beforeTurnId": checkpoint_id,
                });
                self.request(
                    "thread/revert",
                    params,
                    PendingRequest::Revert { checkpoint_id },
                )
            }
            command @ (SessionCommand::Rewind { .. }
            | SessionCommand::PreviewRewind { .. }
            | SessionCommand::UndoRewind { .. }) => {
                if let Some(event) = command
                    .rewind_refusal(RewindFailure::new(RewindFailureReason::Unsupported, None))
                {
                    self.events.emit(event).await;
                }
                Ok(())
            }
            SessionCommand::Compact => self.request(
                "thread/compact/start",
                json!({ "threadId": self.thread_id }),
                PendingRequest::Compact,
            ),
            SessionCommand::SetGoal { objective, status } => {
                let mut params = json!({ "threadId": self.thread_id, "origin": "user" });
                if let Some(objective) = objective {
                    params["objective"] = json!(objective);
                }
                if let Some(status) = status {
                    params["status"] = json!(goal_status_wire(status));
                }
                self.request("thread/goal/set", params, PendingRequest::GoalChange)
            }
            SessionCommand::ClearGoal => self.request(
                "thread/goal/clear",
                json!({ "threadId": self.thread_id, "origin": "user" }),
                PendingRequest::GoalChange,
            ),
            SessionCommand::AskSideQuestion { question, reply } => self.request(
                "thread/turns/list",
                json!({
                    "threadId": self.thread_id,
                    "limit": 1,
                    "sortDirection": "desc",
                    "itemsView": "notLoaded",
                }),
                PendingRequest::SideQuestionTurn { question, reply },
            ),
            SessionCommand::ReadAccountUsage { reply } => self.request(
                "account/rateLimits/read",
                json!({}),
                PendingRequest::AccountUsage(reply),
            ),
            SessionCommand::MoveToBackground { .. }
            | SessionCommand::ReadBackgroundOutput { .. }
            | SessionCommand::RespondWorktree { .. } => Ok(()),
            SessionCommand::MoveTo { cwd } => {
                self.cwd = cwd.clone();
                self.moved_to = Some(cwd);
                Ok(())
            }
            SessionCommand::Suspend | SessionCommand::Shutdown => Ok(()),
        }
    }

    async fn handle_transport(
        &mut self,
        item: Result<ChildOutput, smol::channel::RecvError>,
    ) -> TransportOutcome {
        match item {
            Ok(ChildOutput::Line(line)) => {
                self.handle_line(&line).await;
                TransportOutcome::Continue
            }
            Ok(ChildOutput::Eof) | Err(_) => {
                let status = self.child.exit_status();
                TransportOutcome::Closed(match status {
                    Some(status) => format!("codex app-server exited with {status}"),
                    None => "codex app-server closed stdout".into(),
                })
            }
            Ok(ChildOutput::Error(err)) => TransportOutcome::Fatal(err),
        }
    }

    fn wake_at(&self) -> Option<std::time::Instant> {
        self.background_terminal_read
    }

    async fn wake(&mut self) -> Result<(), String> {
        if self.background_terminal_read.take().is_some() {
            return self.read_background_terminals();
        }
        Ok(())
    }

    async fn settle_shutdown(&mut self) {
        self.clear_retry().await;
    }

    async fn suspend(&mut self) -> smol::Task<()> {
        self.interrupted = true;
        self.clear_retry().await;
        if let Some(turn_id) = self.active_turn.clone()
            && let Err(error) = self.request(
                "turn/interrupt",
                json!({"threadId":self.thread_id,"turnId":turn_id}),
                PendingRequest::Interrupt,
            )
        {
            log::warn!("codex: could not interrupt the running turn: {error}");
        }
        self.stdin.close();
        self.child.exited()
    }

    async fn teardown(mut self, reason: Option<String>) -> Option<String> {
        stop_child(&mut self.child, self.stdin);
        reason.map(|reason| describe_child_failure(reason, None, &mut self.stderr_tail))
    }
}

fn mcp_args(registrations: &[crate::McpRegistration]) -> Vec<String> {
    registrations
        .iter()
        .flat_map(|mcp| ["-c".to_string(), mcp.codex_config_override()])
        .collect()
}

fn describe_child_failure(
    base: String,
    status: Option<std::process::ExitStatus>,
    stderr_tail: &mut StderrTail,
) -> String {
    let mut message = base;
    if let Some(status) = status {
        message.push_str(&format!(" ({status})"));
    }
    stderr_tail.append_to(message, "\nstderr:\n")
}

fn enrich_startup_error(
    err: AgentError,
    status: Option<std::process::ExitStatus>,
    stderr_tail: &mut StderrTail,
) -> AgentError {
    match err {
        AgentError::Protocol(message) => {
            AgentError::Protocol(describe_child_failure(message, status, stderr_tail))
        }
        AgentError::Io(io) => AgentError::Protocol(describe_child_failure(
            format!("I/O error talking to codex: {io}"),
            status,
            stderr_tail,
        )),
        other => other,
    }
}

type Spawned = (
    ProcessTree<Child>,
    BufWriter<ChildStdin>,
    Receiver<ChildOutput>,
    StderrTail,
);

fn spawn_server(
    binary_path: Option<&Path>,
    extra_args: &[String],
    launch_env: &LaunchEnv,
) -> Result<Spawned, AgentError> {
    let binary = crate::resolve_binary(binary_path, "codex")?;
    let mut cmd = crate::process::harness_command(&binary);
    cmd.arg("app-server").args(extra_args);
    if let Some(home) = &launch_env.home
        && let Err(err) = std::fs::create_dir_all(home)
    {
        log::warn!("could not create CODEX_HOME {}: {err}", home.display());
    }
    let crate::process::PipedChild {
        child,
        stdin,
        stdout,
        stderr,
    } = crate::process::spawn_piped_sync(
        &mut cmd,
        ProviderKind::Codex,
        launch_env,
        &binary,
        "codex",
        None,
    )?;
    let (rx, reader) = spawn_line_reader(
        stdout,
        "codex-app-server-stdout",
        Some("failed reading codex stdout"),
        false,
    );
    reader.map_err(|err| AgentError::Spawn(err.to_string()))?;
    let stderr_tail = StderrTail::default();
    stderr_tail
        .spawn(stderr, "codex-app-server-stderr", "codex app-server")
        .map_err(|err| AgentError::Spawn(err.to_string()))?;
    Ok((child, BufWriter::new(stdin), rx, stderr_tail))
}

struct OpenedThread {
    thread_id: String,
    unrevertable: Option<RewindFailureReason>,
    model: String,
    default_model: String,
    config_effort: Option<String>,
    service_tier: Option<String>,
    model_efforts: ModelEfforts,
    models: Option<Vec<ModelSpec>>,
    next_id: i64,
    provider_commands: Vec<ProviderCommand>,
    permission_descriptor: OptionDescriptor,
    effective_permission: String,
    warnings: Vec<String>,
    said: Vec<String>,
}

async fn initialize_and_open_thread(
    opts: &SessionOptions,
    stdin: &mut impl Write,
    lines: &Receiver<ChildOutput>,
) -> Result<OpenedThread, AgentError> {
    initialize(stdin, lines).await?;

    let cwd = opts.cwd.to_string_lossy();
    let permission = requested_permission(&opts.option_selections);
    let (method, mut params) = if let Some(resume) = &opts.resume {
        resume_request(resume, opts.fork.as_ref(), &cwd)?
    } else {
        (
            "thread/start",
            json!({
                "cwd": cwd,
            }),
        )
    };
    params.as_object_mut().expect("thread params").extend(
        permission_params(&permission, false)
            .map_err(AgentError::Protocol)?
            .as_object()
            .expect("permission params")
            .clone(),
    );
    if opts
        .mcp_servers
        .iter()
        .any(|server| server.name == crate::McpRegistration::SERVER_NAME_PREVIEW)
    {
        params["developerInstructions"] = json!(PREVIEW_BROWSER_INSTRUCTIONS);
    }
    if let Some(model) = &opts.model {
        params["model"] = json!(model);
    }
    if let Some(tier) = codex_service_tier(&opts.option_selections) {
        params["serviceTier"] = json!(tier);
    }
    if let Some(config) = thread_config(&opts.option_selections) {
        params["config"] = config;
    }
    send_json(
        stdin,
        &json!({ "id": 2, "method": method, "params": params }),
    )?;
    let mut said = Vec::new();
    let result = wait_for_answer(lines, 2, &mut said).await?;
    let thread_id = result
        .str_ptr("/thread/id")
        .ok_or_else(|| {
            AgentError::Protocol(format!("{method} response omitted thread.id: {result}"))
        })?
        .to_owned();
    let model = result
        .str_at("model")
        .ok_or_else(|| AgentError::Protocol(format!("{method} response omitted model: {result}")))?
        .to_owned();
    let config_effort = result.str_owned("reasoningEffort");
    let service_tier = result.str_owned("serviceTier");
    let effective_permission = effective_permission(&result);
    let unrevertable = (result.pointer("/thread/ephemeral") == Some(&json!(true))
        || result.pointer("/thread/historyMode") != Some(&json!("paginated")))
    .then_some(RewindFailureReason::Unsupported);

    let mut warnings = Vec::new();
    let mut next_id = 3;
    let profiles = request_permission_profiles(&opts.cwd, stdin, lines, &mut next_id, &mut said)
        .await
        .unwrap_or_else(|err| {
            warnings.push(format!("Codex permissionProfile/list failed: {err}"));
            Vec::new()
        });
    let permission_descriptor = permission_descriptor(&profiles, &effective_permission, &result);
    let provider_commands = request_codex_skills(&opts.cwd, stdin, lines, next_id, &mut said)
        .await
        .unwrap_or_else(|err| {
            warnings.push(format!("Codex skills/list failed: {err}"));
            Vec::new()
        });
    next_id += 1;
    let (model_efforts, models) =
        match list_models_raw(stdin, lines, &mut next_id, true, &mut said).await {
            Ok(entries) => (
                ModelEfforts::from_list(&entries),
                Some(map_models(&entries, &opts.launch_env)),
            ),
            Err(err) => {
                warnings.push(format!("Codex model/list failed: {err}"));
                (ModelEfforts::default(), None)
            }
        };
    let default_model = match &opts.model {
        None => model.clone(),
        Some(_) => model_efforts
            .default_model
            .clone()
            .unwrap_or_else(|| model.clone()),
    };
    Ok(OpenedThread {
        thread_id,
        unrevertable,
        model,
        default_model,
        config_effort,
        service_tier,
        model_efforts,
        models,
        next_id,
        provider_commands,
        permission_descriptor,
        effective_permission,
        warnings,
        said,
    })
}

fn resume_thread_id(resume: &ResumeCursor) -> Result<&str, AgentError> {
    resume.str_field(&["thread_id"]).ok_or_else(|| {
        AgentError::Protocol("Codex resume cursor is missing string field `thread_id`".into())
    })
}

fn resume_request(
    resume: &ResumeCursor,
    fork: Option<&ForkPoint>,
    cwd: &str,
) -> Result<(&'static str, Value), AgentError> {
    let mut params = json!({
        "threadId": resume_thread_id(resume)?,
        "cwd": cwd,
    });
    let method = match fork {
        None => "thread/resume",
        Some(ForkPoint::Tail) => "thread/fork",
        Some(ForkPoint::Before { checkpoint_id }) => {
            params["beforeTurnId"] = json!(checkpoint_id);
            "thread/fork"
        }
        Some(ForkPoint::Branch { .. }) => {
            return Err(AgentError::Provider(
                "Codex keeps no branches to go on in".into(),
            ));
        }
    };
    Ok((method, params))
}

async fn request_permission_profiles(
    cwd: &Path,
    stdin: &mut impl Write,
    lines: &Receiver<ChildOutput>,
    next_id: &mut i64,
    said: &mut Vec<String>,
) -> Result<Vec<Value>, AgentError> {
    paginate_data(
        stdin,
        lines,
        next_id,
        "permissionProfile/list",
        json!({ "cwd": cwd.to_string_lossy(), "cursor": Value::Null }),
        said,
    )
    .await
}

async fn request_codex_skills(
    cwd: &Path,
    stdin: &mut impl Write,
    lines: &Receiver<ChildOutput>,
    id: i64,
    said: &mut Vec<String>,
) -> Result<Vec<ProviderCommand>, AgentError> {
    send_json(
        stdin,
        &json!({ "id": id, "method": "skills/list", "params": { "cwds": [cwd.to_string_lossy()] } }),
    )?;
    let result = wait_for_answer(lines, id, said).await?;
    Ok(parse_codex_skills(&result))
}

fn parse_codex_skills(result: &Value) -> Vec<ProviderCommand> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let Some(entries) = result.array_at("data") else {
        return out;
    };
    for entry in entries {
        let Some(skills) = entry.array_at("skills") else {
            continue;
        };
        for skill in skills {
            let Some(name) = skill.str_at("name") else {
                continue;
            };
            let name = name.trim();
            if name.is_empty() || !seen.insert(name.to_owned()) {
                continue;
            }
            let description = skill
                .str_at("description")
                .map(str::to_owned)
                .filter(|s| !s.is_empty());
            out.push(ProviderCommand {
                name: name.to_owned(),
                description,
                kind: ProviderCommandKind::Skill,
                inline: true,
            });
        }
    }
    out
}

fn revert_failure_reason(error: &Value) -> RewindFailureReason {
    let message = error.str_at("message").unwrap_or("");
    if message.contains("ephemeral") || message.contains("paginated") {
        RewindFailureReason::Unsupported
    } else if message.contains("no rollout") {
        RewindFailureReason::TargetNotFound
    } else {
        RewindFailureReason::Other
    }
}

fn describe_rpc_error(error: &Value) -> String {
    let Some(message) = error.str_at("message") else {
        return error.to_string();
    };
    let mut out = message.to_owned();
    if let Some(code) = error.i64_at("code") {
        out.push_str(&format!(" (code {code})"));
    }
    if let Some(data) = error.get("data").filter(|data| !data.is_null()) {
        out.push_str(&format!(": {data}"));
    }
    out
}

async fn wait_for_response(lines: &Receiver<ChildOutput>, id: i64) -> Result<Value, AgentError> {
    wait_for_answer(lines, id, &mut Vec::new()).await
}

async fn wait_for_answer(
    lines: &Receiver<ChildOutput>,
    id: i64,
    said: &mut Vec<String>,
) -> Result<Value, AgentError> {
    loop {
        match lines
            .recv()
            .await
            .map_err(|_| AgentError::Protocol(STDOUT_CLOSED.into()))?
        {
            ChildOutput::Line(line) => {
                let value: Value = serde_json::from_str(&line).map_err(|err| {
                    AgentError::Protocol(format!("invalid JSON from codex: {err}: {line}"))
                })?;
                if value.i64_at("id") != Some(id) || value.get("method").is_some() {
                    said.push(line);
                    continue;
                }
                if let Some(error) = value.get("error") {
                    return Err(AgentError::Provider(describe_rpc_error(error)));
                }
                return value
                    .get("result")
                    .cloned()
                    .ok_or_else(|| AgentError::Protocol(format!("response {id} omitted result")));
            }
            ChildOutput::Eof => {
                return Err(AgentError::Protocol(EXITED.into()));
            }
            ChildOutput::Error(err) => return Err(AgentError::Protocol(err)),
        }
    }
}

fn stop_child(child: &mut ProcessTree<Child>, stdin: impl Write) {
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
}

fn send_json(stdin: &mut impl Write, value: &Value) -> Result<(), AgentError> {
    write_json(stdin, value, None)
}

const STDOUT_CLOSED: &str = "codex stdout closed during startup";
const EXITED: &str = "codex exited during startup";
const EXITED_BEFORE_ANSWERING: &str = "codex exited before answering";

async fn exit_status_once_gone(
    mut child: ProcessTree<Child>,
    err: &AgentError,
) -> (ProcessTree<Child>, Option<std::process::ExitStatus>) {
    let gone = match err {
        AgentError::Protocol(message) => {
            [EXITED, STDOUT_CLOSED, EXITED_BEFORE_ANSWERING].contains(&message.as_str())
        }
        AgentError::Io(error) => error.kind() == std::io::ErrorKind::BrokenPipe,
        _ => false,
    };
    if !gone {
        return (child, None);
    }
    crate::process::unblock(move || {
        let status = child.wait().ok();
        (child, status)
    })
    .await
}

impl Actor {
    async fn capture_read_image(&mut self, item: &mut ThreadItem) {
        use base64::Engine as _;
        let ItemContent::ImageRead { path, image } = &mut item.content else {
            return;
        };
        if let Some(ThreadItem {
            content: ItemContent::ImageRead {
                image: Some(saved), ..
            },
            ..
        }) = self.items.get(&item.id)
        {
            *image = Some(saved.clone());
            return;
        }
        let path = self.cwd.join(path);
        match smol::fs::read(&path).await {
            Ok(bytes) => {
                *image = crate::tool_output::image(
                    Some(crate::tool_output::image_mime_for_extension(&path)),
                    &base64::engine::general_purpose::STANDARD.encode(bytes),
                );
                self.items.insert(item.id.clone(), item.clone());
            }
            Err(error) => log::warn!("could not preserve image read {}: {error}", path.display()),
        }
    }

    async fn handle_auto_review(&mut self, params: &Value) {
        let review = params.get("review").unwrap_or(&Value::Null);
        let status = review.str_at("status").unwrap_or("inProgress");
        let rationale = review.str_at("rationale").unwrap_or_default();
        let Some(id) = params.str_at("reviewId") else {
            return;
        };
        let summary = auto_review_action_summary(params.get("action").unwrap_or(&Value::Null));
        let mut input = json!({"summary":summary, "targetItemId":params.get("targetItemId")});
        if let Some(risk) = review.get("riskLevel").filter(|risk| !risk.is_null()) {
            input["risk"] = risk.clone();
        }
        let family = ToolFamily::Review {
            action: summary,
            risk: review.str_at("riskLevel").map(str::to_owned),
        };
        let item_status = match status {
            "inProgress" => ItemStatus::InProgress,
            "approved" => ItemStatus::Completed,
            _ => ItemStatus::Failed,
        };
        let item = ThreadItem::new(
            id,
            ItemContent::ToolCall {
                image_reads: Vec::new(),
                name: "Auto-reviewer".into(),
                input,
                output: (!rationale.is_empty()).then(|| rationale.to_owned()),
                status: item_status,
                family: Some(Box::new(family)),
                workflow: None,
            },
        );
        self.events
            .emit(if item_status == ItemStatus::InProgress {
                AgentEvent::ItemStarted(item)
            } else {
                AgentEvent::ItemCompleted(item)
            })
            .await;
        if status != "denied" {
            return;
        }
        let Some(event) = guardian_event(params) else {
            return;
        };
        let Some(id) = event.str_at("id") else {
            return;
        };
        if self
            .guardian_denials
            .values()
            .any(|held| held["event"]["id"].as_str() == Some(id))
        {
            return;
        }
        let request_id = format!("guardian:{}", uuid::Uuid::new_v4());
        self.guardian_denials.insert(
            request_id.clone(),
            json!({
                "threadId":params.str_at("threadId").unwrap_or(&self.thread_id),
                "event":event,
            }),
        );
        self.events
            .emit(AgentEvent::ApprovalRequested(ApprovalRequest {
                id: request_id,
                parent_item_id: None,
                turn_id: params.str_at("turnId").map(str::to_owned),
                kind: ApprovalKind::ToolUse {
                    name: "Codex auto-review".into(),
                    input: params.get("action").cloned().unwrap_or(Value::Null),
                    detail: rationale.into(),
                },
                reason: None,
                blocked_path: None,
                options: vec![ApprovalOption::new(
                    "thread/approveGuardianDeniedAction",
                    "Approve this action",
                    ApprovalOptionKind::AllowOnce,
                )],
            }))
            .await;
    }

    async fn emit_model_settings(&mut self, model: &str, effort: Option<&str>, tier: Option<&str>) {
        let effort = self.model_efforts.resolve(model, effort);
        self.events
            .emit(AgentEvent::ProviderOptions {
                descriptors: Vec::new(),
                selections: vec![
                    OptionSelection {
                        id: crate::EFFORT_OPTION_ID.into(),
                        value: json!(effort),
                    },
                    OptionSelection {
                        id: "serviceTier".into(),
                        value: json!(tier.unwrap_or("default")),
                    },
                ],
            })
            .await;
    }

    async fn emit_thread_settings(&mut self, settings: &Value) {
        let model = settings
            .str_at("model")
            .map_or_else(|| self.model.clone(), str::to_owned);
        self.events
            .emit(AgentEvent::SessionModel {
                model: model.clone(),
            })
            .await;
        self.emit_model_settings(
            &model,
            settings.str_at("effort"),
            settings.str_at("serviceTier"),
        )
        .await;
    }

    async fn emit_permissions(&mut self, settings: Option<&Value>) {
        if let OptionDescriptor::Select { options, .. } = &mut self.permission_descriptor {
            let existing = options
                .iter_mut()
                .find(|option| option.value == self.effective_permission);
            let inherited = self
                .effective_permission
                .strip_prefix("effective:")
                .and_then(|value| serde_json::from_str::<Value>(value).ok())
                .unwrap_or(Value::Null);
            match existing {
                Some(option)
                    if settings.is_some()
                        && option.unavailable.as_deref()
                            == Some("Inherited permission configuration") =>
                {
                    *option = current_permission_option(
                        &self.effective_permission,
                        settings.unwrap_or(&inherited),
                    );
                }
                None => options.push(current_permission_option(
                    &self.effective_permission,
                    settings.unwrap_or(&inherited),
                )),
                _ => {}
            }
        }
        self.events
            .emit(AgentEvent::ProviderOptions {
                descriptors: vec![self.permission_descriptor.clone()],
                selections: vec![OptionSelection {
                    id: "permissions".into(),
                    value: json!(self.effective_permission),
                }],
            })
            .await;
    }

    fn read_background_terminals(&mut self) -> Result<(), String> {
        let thread_id = self.thread_id.clone();
        self.request(
            "thread/backgroundTerminals/list",
            json!({ "threadId": thread_id }),
            PendingRequest::BackgroundTerminalList,
        )
    }

    async fn on_background_terminals(&mut self, result: &Value) {
        let now = crate::now_unix_millis();
        let tasks: Vec<crate::BackgroundTask> = result
            .array_at("data")
            .into_iter()
            .flatten()
            .filter_map(|terminal| {
                let id = terminal.str_at("processId")?;
                let known = self.background_terminals.iter().find(|task| task.id == id);
                Some(crate::BackgroundTask {
                    id: id.to_owned(),
                    name: terminal.str_at("command").unwrap_or(id).to_owned(),
                    kind: crate::BackgroundKind::Command,
                    item_id: terminal.str_at("itemId").map(str::to_owned),
                    started_at: known.map_or(now, |known| known.started_at),
                    started_reported: false,
                })
            })
            .collect();
        self.background_terminal_read =
            (!tasks.is_empty()).then(|| self.clock.now() + BACKGROUND_TERMINAL_READ_INTERVAL);
        if tasks == self.background_terminals {
            return;
        }
        let backgrounded: Vec<String> = tasks
            .iter()
            .filter_map(|task| task.item_id.clone())
            .filter(|item_id| {
                !self
                    .background_terminals
                    .iter()
                    .any(|known| known.item_id.as_ref() == Some(item_id))
            })
            .collect();
        for item_id in backgrounded {
            self.events
                .emit(AgentEvent::ItemBackgrounded {
                    item_id,
                    parent_item_id: None,
                })
                .await;
        }
        self.background_terminals = tasks.clone();
        let count = tasks.len();
        self.events
            .emit(AgentEvent::BackgroundTaskList { tasks })
            .await;
        self.events
            .emit(AgentEvent::BackgroundTasksChanged { count })
            .await;
    }

    fn sample_latest_turn(
        &mut self,
        turns: &Value,
        question: String,
        reply: Sender<Result<crate::SideAnswer, String>>,
    ) {
        if let Some(error) = turns.get("error") {
            let _ = reply.try_send(Err(describe_rpc_error(error)));
            return;
        }
        let Some(turn_id) = turns.str_ptr("/result/data/0/id").map(str::to_owned) else {
            let _ = reply.try_send(Err("Codex has no turn to ask about yet".to_owned()));
            return;
        };
        let params = json!({
            "threadId": self.thread_id,
            "expectedTurnId": turn_id,
            "allowInProgressTurn": true,
            "prompt": question,
        });
        if let Err(error) = self.request(
            "thread/sample",
            params,
            PendingRequest::SideQuestion(reply.clone()),
        ) {
            let _ = reply.try_send(Err(error));
        }
    }

    fn request(&mut self, method: &str, params: Value, kind: PendingRequest) -> Result<(), String> {
        let id = self.next_id;
        self.next_id += 1;
        send_json(
            &mut self.stdin,
            &json!({ "id": id, "method": method, "params": params }),
        )
        .map_err(|e| e.to_string())?;
        self.pending_requests.insert(id, kind);
        Ok(())
    }

    async fn clear_retry(&mut self) {
        if self.retry.take().is_some() {
            self.events
                .emit(AgentEvent::TurnRetry { retry: None })
                .await;
        }
    }

    fn retry_turn(&mut self) -> Result<(), String> {
        if self
            .pending_requests
            .values()
            .any(|request| matches!(request, PendingRequest::TurnStart { .. }))
        {
            return Ok(());
        }
        let mut params = self.build_turn_params("", self.last_turn_options.as_ref(), &[]);
        params["input"] = json!([]);
        self.continuing = true;
        self.request(
            "turn/start",
            params,
            PendingRequest::TurnStart {
                permission: self.requested_permission.clone(),
                settings: None,
                moved_to: self.moved_to.clone(),
            },
        )
    }

    fn build_turn_params(
        &self,
        text: &str,
        options: Option<&TurnOptions>,
        attachments: &[Attachment],
    ) -> Value {
        let effort = options
            .and_then(|o| o.effort.clone())
            .or_else(|| self.effort.clone());

        let mut params = json!({
            "threadId": self.thread_id,
            "input": user_input(text, attachments),
        });
        let permission = permission_params(&self.requested_permission, true)
            .expect("the thread start and SetOption accept only mappable permissions");
        params
            .as_object_mut()
            .expect("turn params")
            .extend(permission.as_object().expect("permission params").clone());
        if let Some(effort) = &effort {
            params["effort"] = json!(effort);
        }
        if let Some(cwd) = &self.moved_to {
            params["cwd"] = json!(cwd.to_string_lossy());
        }
        if let Some(tier) = &self.service_tier {
            params["serviceTier"] = json!(tier);
        }
        if let Some(instructions) = &self.instructions {
            params["additionalContext"] = json!({
                "tcode": {"kind": "application", "value": instructions},
            });
        }

        let chosen = effort.as_deref().or(self.config_effort.as_deref());
        params["collaborationMode"] = json!({
            "mode": "default",
            "settings": {
                "model": self.model,
                "reasoning_effort": self.model_efforts.resolve(&self.model, chosen),
                "developer_instructions": null,
            }
        });

        log::debug!(
            "codex turn/start: effort={:?} serviceTier={:?}",
            effort,
            self.service_tier
        );
        params
    }

    async fn handle_line(&mut self, line: &str) {
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(err) => {
                self.events
                    .emit(AgentEvent::Error {
                        message: format!("invalid JSON from codex: {err}: {line}"),
                        fatal: false,
                    })
                    .await;
                return;
            }
        };
        if value.get("method").is_some() && value.get("id").is_some() {
            self.handle_server_request(&value).await;
        } else if let Some(method) = value.str_at("method") {
            self.handle_notification(method, value.get("params").unwrap_or(&Value::Null))
                .await;
        } else if let Some(id) = value.i64_at("id") {
            let pending = self.pending_requests.remove(&id);
            let reread_background_terminals =
                matches!(pending, Some(PendingRequest::BackgroundTerminalStop { .. }));
            let pending = match pending {
                Some(PendingRequest::SideQuestionTurn { question, reply }) => {
                    self.sample_latest_turn(&value, question, reply);
                    return;
                }
                Some(PendingRequest::SideQuestion(reply)) => {
                    let _ = reply.try_send(match value.get("error") {
                        Some(error) => Err(describe_rpc_error(error)),
                        None => Ok(crate::SideAnswer {
                            text: value
                                .str_ptr("/result/text")
                                .map(str::to_owned)
                                .filter(|text| !text.trim().is_empty()),
                            instructions: None,
                        }),
                    });
                    return;
                }
                other => other,
            };
            if let Some(PendingRequest::AccountUsage(reply)) = &pending {
                let result = match value.get("error") {
                    Some(error) => Err(describe_rpc_error(error)),
                    None => value
                        .get("result")
                        .cloned()
                        .ok_or_else(|| format!("response {id} omitted result")),
                };
                let _ = reply.try_send(result);
                return;
            }
            if let Some(PendingRequest::Revert { checkpoint_id }) = pending {
                self.finish_revert(checkpoint_id, &value).await;
                return;
            }
            if let Some(PendingRequest::BackgroundTerminalList) = &pending {
                match value.get("result") {
                    Some(result) => self.on_background_terminals(result).await,
                    None => log::debug!("Codex background terminals unavailable: {value}"),
                }
                return;
            }
            if let Some(PendingRequest::GoalSnapshot) = &pending {
                match value.pointer("/result/goal") {
                    Some(goal) => {
                        self.events
                            .emit(AgentEvent::GoalUpdated {
                                goal: map_goal(goal),
                            })
                            .await
                    }
                    None => log::debug!("Codex goal snapshot unavailable: {value}"),
                }
                return;
            }
            if let Some(PendingRequest::SubagentMetadata { parent_id }) = &pending {
                if let Some(thread) = value.pointer("/result/thread") {
                    self.update_subagent_metadata(parent_id, thread).await;
                } else {
                    log::warn!("Codex child metadata unavailable for {parent_id}: {value}");
                }
                return;
            }
            if let Some(PendingRequest::Steer { request_id, .. }) = &pending
                && (value.get("error").is_some() || value.get("result").is_none())
            {
                self.events
                    .emit(AgentEvent::SteerRejected {
                        request_id: request_id.clone(),
                    })
                    .await;
            } else if let Some(error) = value.get("error") {
                self.events
                    .emit(AgentEvent::Error {
                        message: format!(
                            "Codex request {} failed: {}",
                            pending_name(pending.as_ref()),
                            describe_rpc_error(error)
                        ),
                        fatal: false,
                    })
                    .await;
                self.fail_rejected_turn_start(pending.as_ref()).await;
            } else if value.get("result").is_none() {
                self.events
                    .emit(AgentEvent::Error {
                        message: format!(
                            "Codex request {} returned no result",
                            pending_name(pending.as_ref())
                        ),
                        fatal: false,
                    })
                    .await;
                self.fail_rejected_turn_start(pending.as_ref()).await;
            } else {
                match pending {
                    Some(PendingRequest::TurnStart {
                        permission,
                        settings,
                        moved_to,
                    }) => {
                        if moved_to.is_some() && moved_to == self.moved_to {
                            self.moved_to = None;
                        }
                        if let Some(turn_id) = value.str_ptr("/result/turn/id") {
                            self.active_turn.get_or_insert_with(|| turn_id.to_owned());
                        }
                        self.effective_permission = settings
                            .as_ref()
                            .map(effective_permission)
                            .unwrap_or(permission);
                        self.emit_permissions(settings.as_ref()).await;
                        if let Some(settings) = &settings {
                            self.emit_thread_settings(settings).await;
                        }
                    }
                    Some(PendingRequest::Steer { request_id, text }) => {
                        self.pending_steers.push((request_id, text));
                    }
                    Some(PendingRequest::GuardianApproval {
                        request_id,
                        decision,
                    }) => {
                        self.guardian_denials.remove(&request_id);
                        self.events
                            .emit(AgentEvent::ApprovalResolved {
                                request_id,
                                decision,
                            })
                            .await;
                    }
                    _ => {}
                }
            }
            if reread_background_terminals {
                let _ = self.read_background_terminals();
            }
        }
    }

    async fn finish_revert(&mut self, checkpoint_id: String, response: &Value) {
        let event = if let Some(error) = response.get("error") {
            AgentEvent::RewindFailed {
                checkpoint_id,
                mode: RewindMode::Conversation,
                failure: RewindFailure::new(
                    revert_failure_reason(error),
                    describe_rpc_error(error),
                ),
            }
        } else {
            if let Some(turn_id) = self.active_turn.take() {
                self.clear_retry().await;
                self.events
                    .emit(AgentEvent::TurnCompleted {
                        turn_id,
                        status: TurnStatus::Interrupted,
                        usage: None,
                    })
                    .await;
            }
            self.interrupted = false;
            self.async_questions = None;
            self.pending_steers.clear();
            self.approvals.clear();
            self.guardian_denials.clear();
            self.user_inputs.clear();
            self.elicitations.clear();
            AgentEvent::RewindCompleted {
                checkpoint_id,
                mode: RewindMode::Conversation,
                prefill: None,
                prefill_attachments: Vec::new(),
                later_history: LaterHistory::Truncated,
                files: None,
                incomplete: None,
                undo_token: None,
            }
        };
        self.events.emit(event).await;
    }

    async fn accept_echoed_steer(&mut self, item: &Value) {
        let echoed = user_message_text(item);
        let Some(position) = self
            .pending_steers
            .iter()
            .position(|(_, text)| *text == echoed)
        else {
            return;
        };
        let (request_id, _) = self.pending_steers.remove(position);
        self.events
            .emit(AgentEvent::SteerAccepted { request_id })
            .await;
    }

    async fn fail_rejected_turn_start(&mut self, pending: Option<&PendingRequest>) {
        if !matches!(pending, Some(PendingRequest::TurnStart { .. })) || self.active_turn.is_some()
        {
            return;
        }
        self.clear_retry().await;
        self.events
            .emit(AgentEvent::TurnCompleted {
                turn_id: String::new(),
                status: TurnStatus::Failed,
                usage: None,
            })
            .await;
    }

    async fn on_server_request_resolved(&mut self, params: &Value) {
        let Some(id) = params.get("requestId") else {
            return;
        };
        let rpc = request_id_string(id);
        let asked = |held: &Value| request_id_string(held) == rpc;
        let Some(request_id) = self
            .approvals
            .iter()
            .find(|(_, approval)| asked(&approval.rpc_id))
            .map(|(key, _)| key)
            .or_else(|| {
                self.user_inputs
                    .iter()
                    .find(|(_, held)| asked(held))
                    .map(|(key, _)| key)
            })
            .or_else(|| {
                self.elicitations
                    .iter()
                    .find(|(_, elicitation)| asked(&elicitation.rpc_id))
                    .map(|(key, _)| key)
            })
            .cloned()
        else {
            return;
        };
        let event = if let Some(approval) = self.approvals.remove(&request_id) {
            self.events
                .emit(AgentEvent::ApprovalResolved {
                    request_id,
                    decision: ApprovalDecision::Cancel,
                })
                .await;
            let Some(mut item) = approval
                .item_id
                .and_then(|item_id| self.items.get(&item_id).cloned())
                .filter(|item| item_status(&item.content) == ItemStatus::InProgress)
            else {
                return;
            };
            if let ItemContent::CommandExecution { status, .. }
            | ItemContent::FileChange { status, .. } = &mut item.content
            {
                *status = ItemStatus::Interrupted;
            } else {
                return;
            }
            self.items.insert(item.id.clone(), item.clone());
            AgentEvent::ItemCompleted(item)
        } else if self.user_inputs.remove(&request_id).is_some()
            || self.elicitations.remove(&request_id).is_some()
        {
            AgentEvent::UserInputResolved {
                request_id,
                answers: serde_json::Map::new(),
            }
        } else {
            return;
        };
        self.events.emit(event).await;
    }

    async fn on_terminal_interaction(&mut self, params: &Value) {
        let (Some(item_id), Some(stdin)) = (params.str_at("itemId"), params.str_at("stdin")) else {
            return;
        };
        let buffer = self.terminal_input.entry(item_id.to_owned()).or_default();
        let lines = typed_lines(buffer, stdin);
        if buffer.is_empty() {
            self.terminal_input.remove(item_id);
        }
        if lines.is_empty() {
            return;
        }
        let Some(item) = self.items.get_mut(item_id) else {
            return;
        };
        let ItemContent::CommandExecution { input, .. } = &mut item.content else {
            return;
        };
        input.extend(lines);
        let item = item.clone();
        self.events.emit(AgentEvent::ItemUpdated(item)).await;
    }

    async fn emit_delta(&self, params: &Value, kind: DeltaKind) {
        if let (Some(item_id), Some(text)) = (params.str_at("itemId"), params.str_at("delta")) {
            self.events
                .emit(AgentEvent::Delta {
                    item_id: item_id.into(),
                    kind,
                    text: text.into(),
                })
                .await;
        }
    }
}

#[cfg(test)]
mod tests;

pub(crate) mod plugins;
mod questions;
mod record;
mod side_question;
mod subagents;
mod watchdog;

use crate::{JsonValueExt as _, MutexExt as _};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use agent_client_protocol::v1::schema as acp;
use serde_json::{Map, Value, json};
use smol::channel::Sender;

use crate::acp_session::{
    self, Connection, ConnectionExt as _, Dialect, Established, Launch, Session, Setup, State,
    TurnEnd, describe, is_auth_required, prompt_status,
};
use crate::{
    AgentError, AgentEvent, Attachment, ItemContent, ItemStatus, LaunchEnv, ModelSpec,
    OptionDescriptor, OptionRole, ProviderKind, ResumeCursor, SessionHandle, SessionOptions,
    SessionProcesses, ThreadItem,
};

pub fn state_dirs(launch_env: &LaunchEnv) -> Vec<PathBuf> {
    launch_env
        .child_home(ProviderKind::Antigravity)
        .map(|home| home.join(".gemini").join("antigravity-cli"))
        .into_iter()
        .collect()
}

pub fn mcp_config_path(launch_env: &LaunchEnv) -> Option<PathBuf> {
    launch_env
        .child_home(ProviderKind::Antigravity)
        .map(|home| home.join(".gemini").join("config").join("mcp_config.json"))
}

pub async fn start(opts: SessionOptions) -> Result<SessionHandle, AgentError> {
    if opts.fork.is_some() {
        return Err(AgentError::Protocol(
            "session fork is not supported for Antigravity".into(),
        ));
    }
    under_either_sign_in(opts.launch_env.clone(), |launch_env| {
        let opts = SessionOptions {
            launch_env,
            ..opts.clone()
        };
        acp_session::start(ProviderKind::Antigravity, Antigravity::default(), opts)
    })
    .await
}

const FORCE_FILE_SIGN_IN: &str = "AGY_CLI_FORCE_FILE_TOKEN_STORAGE";

// upstream: #1319
async fn under_either_sign_in<T, F: Future<Output = Result<T, AgentError>>>(
    launch_env: LaunchEnv,
    ask: impl Fn(LaunchEnv) -> F,
) -> Result<T, AgentError> {
    let answer = ask(launch_env.clone()).await;
    let chosen = launch_env
        .child_path(ProviderKind::Antigravity, FORCE_FILE_SIGN_IN)
        .filter(|value| !value.as_os_str().is_empty());
    match file_sign_in_after(&answer, launch_env, chosen) {
        Some(launch_env) => {
            log::info!(
                "antigravity: default authentication failed; trying the sign-in agy keeps in a file"
            );
            ask(launch_env).await
        }
        None => answer,
    }
}

fn file_sign_in_after<T>(
    answer: &Result<T, AgentError>,
    mut launch_env: LaunchEnv,
    chosen: Option<PathBuf>,
) -> Option<LaunchEnv> {
    if chosen.is_some() || !matches!(answer, Err(AgentError::SignedOut(_))) {
        return None;
    }
    launch_env.env.push((FORCE_FILE_SIGN_IN.into(), "1".into()));
    Some(launch_env)
}

pub async fn list_models(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
    processes: &SessionProcesses,
) -> Result<Vec<ModelSpec>, AgentError> {
    under_either_sign_in(launch_env, |launch_env| {
        models_of_a_session(binary_path.clone(), launch_env, processes)
    })
    .await
}

async fn models_of_a_session(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
    processes: &SessionProcesses,
) -> Result<Vec<ModelSpec>, AgentError> {
    outside_a_thread(
        binary_path,
        launch_env,
        processes,
        async move |connection, init, cwd| {
            let new = create_session(connection, cwd).await?;
            let models = list_session_models(connection, &new).await;
            close_session(connection, init, &new.session_id).await;
            if models.is_empty() {
                return Err(models_not_loaded());
            }
            Ok(models)
        },
    )
    .await
}

pub async fn signed_in(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
) -> Result<bool, AgentError> {
    match signed_in_env(binary_path, launch_env).await {
        Ok(_) => Ok(true),
        Err(AgentError::SignedOut(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

async fn signed_in_env(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
) -> Result<LaunchEnv, AgentError> {
    under_either_sign_in(launch_env, |launch_env| {
        let binary_path = binary_path.clone();
        async move {
            open_and_close_session(binary_path, launch_env.clone()).await?;
            Ok(launch_env)
        }
    })
    .await
}

// upstream: #1319
async fn other_signed_in_env(
    binary_path: Option<PathBuf>,
    launch_env: &LaunchEnv,
) -> Option<LaunchEnv> {
    let (found, signed_in) = smol::channel::bounded(1);
    let search = signed_in_env(binary_path, launch_env.clone());
    smol::spawn(async move { found.send(search.await).await }).detach();
    let signed_in = signed_in.recv().await.ok()?.ok()?;
    (signed_in != *launch_env).then_some(signed_in)
}

async fn open_and_close_session(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
) -> Result<(), AgentError> {
    outside_a_thread(
        binary_path,
        launch_env,
        &SessionProcesses::default(),
        async move |connection, init, cwd| {
            let new = create_session(connection, cwd).await?;
            close_session(connection, init, &new.session_id).await;
            Ok(())
        },
    )
    .await
}

pub async fn sign_out(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
) -> Result<(), AgentError> {
    outside_a_thread(
        binary_path,
        launch_env,
        &SessionProcesses::default(),
        async move |connection, init, _cwd| {
            if init.agent_capabilities.auth.logout.is_none() {
                return Err(AgentError::Provider(
                    "This Antigravity version does not sign out over ACP. Run `/logout` in `agy`."
                        .into(),
                ));
            }
            connection
                .call(acp::LogoutRequest::new())
                .await
                .map(|_| ())
                .map_err(|err| {
                    AgentError::Provider(format!(
                        "Antigravity could not sign out: {}",
                        describe(&err)
                    ))
                })
        },
    )
    .await
}

async fn outside_a_thread<R: Send + 'static>(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
    processes: &SessionProcesses,
    ask: impl AsyncFnOnce(&Connection, &acp::InitializeResponse, &Path) -> Result<R, AgentError>
    + Send
    + 'static,
) -> Result<R, AgentError> {
    let opts =
        SessionOptions::for_query(PathBuf::new(), binary_path, launch_env, processes.clone());
    acp_session::probe_in_temp_dir(
        "tcode-agy-probe",
        "could not make a directory to start Antigravity in",
        ProviderKind::Antigravity,
        Antigravity::default(),
        opts,
        ask,
    )
    .await
}

async fn sign_in_and_retry<T>(
    connection: &Connection,
    request: impl AsyncFn() -> Result<T, agent_client_protocol::Error>,
) -> Result<T, agent_client_protocol::Error> {
    let result = request().await;
    if matches!(&result, Err(err) if is_auth_required(err)) {
        let _ = connection
            .call(acp::AuthenticateRequest::new("gemini-api-key"))
            .await;
        return request().await;
    }
    result
}

async fn create_session(
    connection: &Connection,
    cwd: &Path,
) -> Result<acp::NewSessionResponse, AgentError> {
    sign_in_and_retry(connection, || {
        connection.call(acp::NewSessionRequest::new(cwd.to_path_buf()))
    })
    .await
    .map_err(|err| {
        if is_auth_required(&err) {
            signed_out()
        } else {
            AgentError::Protocol(format!(
                "Antigravity could not open a session: {}",
                describe(&err)
            ))
        }
    })
}

async fn close_session(
    connection: &Connection,
    init: &acp::InitializeResponse,
    session_id: &acp::SessionId,
) {
    acp_session::close_if_supported(connection, init, session_id, "antigravity").await;
}

fn models_not_loaded() -> AgentError {
    AgentError::ModelsNotLoaded(
        "Antigravity started without a model list. It loads the list from Google, so check the network, proxy or VPN."
            .into(),
    )
}

fn offers_models(config_options: &[acp::SessionConfigOption]) -> bool {
    !acp_session::catalog(ProviderKind::Antigravity, None, Some(config_options))
        .models
        .is_empty()
}

const UNKNOWN_MODEL: &str = "unknown model key";

#[derive(Default)]
pub(super) struct ModelWatch {
    answered: AtomicBool,
    unknown: AtomicBool,
}

impl ModelWatch {
    fn hear(&self, update: &acp::SessionUpdate) {
        match update {
            acp::SessionUpdate::ToolCall(_) | acp::SessionUpdate::AgentThoughtChunk(_) => {
                self.answered.store(true, Ordering::Relaxed);
            }
            acp::SessionUpdate::AgentMessageChunk(chunk) => {
                if let acp::ContentBlock::Text(text) = &chunk.content {
                    self.read(&text.text);
                }
            }
            _ => {}
        }
    }

    fn read(&self, said: &str) {
        if said.contains(UNKNOWN_MODEL) {
            self.unknown.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn turn_ended(&self, status: crate::TurnStatus) -> Option<AgentEvent> {
        let unknown = self.unknown.swap(false, Ordering::Relaxed);
        if status == crate::TurnStatus::Completed {
            self.answered.store(true, Ordering::Relaxed);
        }
        (unknown && status == crate::TurnStatus::Failed).then(|| AgentEvent::ModelsLost {
            progressed: self.answered.load(Ordering::Relaxed),
        })
    }
}

async fn list_session_models(
    connection: &Connection,
    new: &acp::NewSessionResponse,
) -> Vec<ModelSpec> {
    let initial = new.config_options.as_deref().unwrap_or_default();
    let mut models =
        acp_session::catalog(ProviderKind::Antigravity, new.modes.as_ref(), Some(initial)).models;
    let model_config_id = acp_session::model_config_option(initial).map(|option| option.id.clone());
    let initial_options = model_options(initial);
    for spec in &mut models {
        if spec.is_default {
            spec.options = initial_options.clone();
            continue;
        }
        let Some(config_id) = &model_config_id else {
            continue;
        };
        match connection
            .call(acp::SetSessionConfigOptionRequest::new(
                new.session_id.clone(),
                config_id.clone(),
                acp::SessionConfigOptionValue::value_id(acp::SessionConfigValueId::new(
                    spec.id.as_str(),
                )),
            ))
            .await
        {
            Ok(response) => {
                spec.options = model_options(&response.config_options);
            }
            Err(err) => {
                log::warn!(
                    "antigravity: could not read options for model `{}`: {}",
                    spec.id,
                    describe(&err)
                );
            }
        }
    }
    models
}

fn model_to_write(
    config_options: &[acp::SessionConfigOption],
    chosen: Option<&str>,
) -> Option<(acp::SessionConfigId, String)> {
    let option = acp_session::model_config_option(config_options)?;
    let acp::SessionConfigKind::Select(select) = &option.kind else {
        return None;
    };
    let model = chosen.map_or_else(|| select.current_value.0.to_string(), str::to_owned);
    Some((option.id.clone(), model))
}

fn model_options(config_options: &[acp::SessionConfigOption]) -> Vec<OptionDescriptor> {
    acp_session::catalog(ProviderKind::Antigravity, None, Some(config_options))
        .options
        .into_iter()
        .filter(|descriptor| {
            !matches!(
                descriptor,
                OptionDescriptor::Select {
                    role: OptionRole::Permission,
                    ..
                } | OptionDescriptor::Boolean {
                    role: OptionRole::Permission,
                    ..
                }
            )
        })
        .collect()
}

const USAGE_ARGS: [&str; 2] = ["usage", "--json"];

pub async fn read_usage(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
) -> Result<Value, AgentError> {
    if launch_env
        .child_path(ProviderKind::Antigravity, "GEMINI_API_KEY")
        .is_some_and(|key| !key.as_os_str().is_empty())
    {
        return Err(AgentError::Provider(
            "Antigravity reports usage only for a Google sign-in, not for GEMINI_API_KEY.".into(),
        ));
    }
    let report = usage_report(binary_path.as_deref(), &launch_env).await;
    if report
        .as_ref()
        .is_ok_and(|report| report.str_at("status") == Some("SUCCESS"))
    {
        return report;
    }
    match other_signed_in_env(binary_path.clone(), &launch_env).await {
        Some(launch_env) => usage_report(binary_path.as_deref(), &launch_env).await,
        None => report,
    }
}

fn spent_allowance_reset(usage: &Value, model: &str) -> Option<u64> {
    let allowance = if model.starts_with("gemini") {
        "gemini-"
    } else {
        "3p-"
    };
    usage
        .arr_ptr("/command/data/groups")?
        .iter()
        .flat_map(|group| group.arr_slice("buckets"))
        .filter(|bucket| {
            bucket
                .str_at("id")
                .is_some_and(|id| id.starts_with(allowance))
                && bucket
                    .f64_at("remaining_fraction")
                    .is_some_and(|left| left <= 0.0)
        })
        .filter_map(|bucket| acp_session::unix_secs(bucket.str_at("reset_time")?))
        .max()
}

async fn usage_report(
    binary_path: Option<&Path>,
    launch_env: &LaunchEnv,
) -> Result<Value, AgentError> {
    let binary = crate::resolve_binary(binary_path, "agy")?;
    let binary_display = binary.to_string_lossy().into_owned();
    let mut cmd = crate::process::command(&binary);
    cmd.args(USAGE_ARGS).current_dir(std::env::temp_dir());
    for (key, value) in launch_env.pairs(ProviderKind::Antigravity) {
        cmd.env(key, value);
    }
    let output = crate::process::tree_output(cmd)
        .await
        .map_err(|err| AgentError::Spawn(format!("spawning `{binary_display}`: {err}")))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let envelope = serde_json::from_str(&stdout);
    if output.status.success() || envelope.is_ok() {
        return envelope.map_err(|err| {
            AgentError::Protocol(format!(
                "Antigravity usage response was not valid JSON: {err}"
            ))
        });
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(AgentError::Provider(if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        output.status.to_string()
    }))
}

fn signed_out() -> AgentError {
    AgentError::SignedOut(
        "Antigravity authentication failed. A temporary network issue may have interrupted sign-in. Check your connection and try again. If this persists, sign in or set GEMINI_API_KEY in Settings → Harnesses → Antigravity."
            .into(),
    )
}

pub(crate) fn launch_args(
    has_mcp_servers: bool,
    full_access: bool,
    extra_args: &[String],
) -> Vec<String> {
    let mut args = vec!["acp".to_string()];
    if has_mcp_servers && !extra_args.iter().any(|arg| arg == "--process-per-session") {
        args.push("--process-per-session".to_string());
    }
    if full_access
        && !extra_args
            .iter()
            .any(|arg| arg == "--dangerously-skip-permissions")
    {
        args.push("--dangerously-skip-permissions".to_string());
    }
    args.extend(extra_args.iter().cloned());
    args
}

pub(crate) fn appends_instructions(init: &acp::InitializeResponse) -> bool {
    init.agent_capabilities
        .meta
        .as_ref()
        .and_then(|meta| meta.get("antigravity"))
        .and_then(|ag| ag.get("systemPrompt"))
        .and_then(|sp| sp.get("append"))
        .and_then(Value::as_bool)
        == Some(true)
}

pub(crate) fn session_meta(
    init: &acp::InitializeResponse,
    instructions: Option<&str>,
    eager_mcp_servers: &[String],
) -> Option<acp::Meta> {
    let mut antigravity = Map::new();
    if let Some(instructions) = instructions.filter(|text| !text.trim().is_empty())
        && appends_instructions(init)
    {
        antigravity.insert(
            "systemPrompt".to_string(),
            json!({ "append": instructions }),
        );
    }
    if !eager_mcp_servers.is_empty() {
        antigravity.insert("eagerMcpServers".to_string(), json!(eager_mcp_servers));
    }
    if antigravity.is_empty() {
        return None;
    }
    let mut meta = Map::new();
    meta.insert("antigravity".to_string(), Value::Object(antigravity));
    Some(meta)
}

pub(super) fn titled_tool(title: &str) -> Option<&str> {
    let name = title.strip_prefix("Run ")?;
    Some(name.strip_suffix('?').unwrap_or(name))
}

pub(super) fn proxied_mcp_tool(input: &Value) -> Option<String> {
    Some(format!(
        "{}/{}",
        input.str_at("ServerName").filter(|name| !name.is_empty())?,
        input.str_at("ToolName").filter(|name| !name.is_empty())?
    ))
}

pub(super) fn normalize_mcp_tool_name(raw: &str, mcp_servers: &[String]) -> Option<String> {
    let stripped = titled_tool(raw).unwrap_or(raw);
    let rest = stripped.strip_prefix("mcp_")?;
    mcp_servers
        .iter()
        .filter_map(|server| {
            let exact = rest
                .strip_prefix(server.as_str())
                .and_then(|tail| tail.strip_prefix('_'))
                .map(|tool| (server.len(), server.as_str(), tool));
            let sanitized = || {
                let namespace: String = server
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                    .collect();
                rest.strip_prefix(&namespace)
                    .and_then(|tail| tail.strip_prefix('_'))
                    .map(|tool| (namespace.len(), server.as_str(), tool))
            };
            exact
                .or_else(sanitized)
                .filter(|(_, _, tool)| !tool.is_empty())
        })
        .max_by_key(|(length, _, _)| *length)
        .map(|(_, server, tool)| format!("{server}/{tool}"))
}

#[derive(Default)]
struct Antigravity {
    record: Mutex<Option<SessionRecord>>,
    model_tailer: Mutex<Option<record::ParentModelTailer>>,
    proactive: Arc<Mutex<subagents::ProactiveTracker>>,
    spawned_subagents: Mutex<HashMap<String, subagents::SpawnedSubagent>>,
    plan_mode_calls: Mutex<HashMap<String, PlanModeCall>>,
    watcher: Mutex<Option<Sender<subagents::WatcherCommand>>>,
    watchdog: Arc<watchdog::Watchdog>,
    models: Arc<ModelWatch>,
    clock: Mutex<Option<crate::Clock>>,
    launched_as: Mutex<Option<Invocation>>,
    mcp_servers: Arc<Mutex<Vec<String>>>,
}

#[derive(Clone)]
struct Invocation {
    binary: Option<PathBuf>,
    env: LaunchEnv,
    extra_args: Vec<String>,
}

#[derive(Clone)]
struct SessionRecord {
    path: PathBuf,
    transcript: PathBuf,
}

#[derive(Clone)]
enum PlanModeCall {
    Exit { plan: String },
    Enter { reason: Option<String> },
}

impl PlanModeCall {
    fn from_tool_call(call: &acp::ToolCall) -> Option<Self> {
        match titled_tool(&call.title)? {
            "exit_plan_mode" => {
                let plan = plan_input(call.raw_input.as_ref())?;
                Some(Self::Exit { plan })
            }
            "enter_plan_mode" => Some(Self::Enter {
                reason: reason_input(call.raw_input.as_ref()),
            }),
            _ => None,
        }
    }

    fn apply_raw_input(&mut self, raw_input: Option<&Value>) {
        match self {
            Self::Exit { plan } => {
                if let Some(updated) = plan_input(raw_input) {
                    *plan = updated;
                }
            }
            Self::Enter { reason } => {
                if let Some(updated) = reason_input(raw_input) {
                    *reason = Some(updated);
                }
            }
        }
    }

    fn item_content(&self) -> ItemContent {
        match self {
            Self::Exit { plan } => ItemContent::Plan {
                markdown: plan.clone(),
            },
            Self::Enter { reason } => ItemContent::PlanModeEntered {
                reason: reason.clone(),
            },
        }
    }

    fn failed_tool_call(&self, output: Option<String>) -> ItemContent {
        let (name, input) = match self {
            Self::Exit { plan } => ("exit_plan_mode", json!({ "plan": plan })),
            Self::Enter { reason } => (
                "enter_plan_mode",
                reason
                    .as_ref()
                    .map_or_else(|| json!({}), |reason| json!({ "reason": reason })),
            ),
        };
        ItemContent::ToolCall {
            image_reads: Vec::new(),
            name: name.to_owned(),
            input,
            output,
            status: ItemStatus::Failed,
            family: None,
            workflow: None,
        }
    }
}

fn plan_input(raw_input: Option<&Value>) -> Option<String> {
    raw_input?
        .str_at("plan")
        .filter(|plan| !plan.trim().is_empty())
        .map(str::to_owned)
}

fn reason_input(raw_input: Option<&Value>) -> Option<String> {
    raw_input?
        .str_at("reason")
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .map(str::to_owned)
}

impl Antigravity {
    fn send_watcher(&self, command: subagents::WatcherCommand) {
        if let Some(tx) = self.watcher.lock_recover().as_ref() {
            let _ = tx.try_send(command);
        }
    }

    fn session_record(&self) -> Option<SessionRecord> {
        self.record.lock_recover().clone()
    }

    fn poll_served_models(&self) -> Vec<AgentEvent> {
        let mut guard = self.model_tailer.lock_recover();
        guard.as_mut().map_or_else(Vec::new, |t| t.poll())
    }

    fn starts_proactive_turn(&self, state: &State, update: &acp::SessionUpdate) -> bool {
        if state.turn().is_some() {
            return false;
        }
        match update {
            acp::SessionUpdate::AgentMessageChunk(chunk)
            | acp::SessionUpdate::AgentThoughtChunk(chunk) => !chunk_is_empty(&chunk.content),
            acp::SessionUpdate::ToolCall(acp::ToolCall { tool_call_id, .. })
            | acp::SessionUpdate::ToolCallUpdate(acp::ToolCallUpdate { tool_call_id, .. }) => {
                let id = tool_call_id.0.as_ref();
                !state.has_tool(id)
                    && !self.spawned_subagents.lock_recover().contains_key(id)
                    && !self.plan_mode_calls.lock_recover().contains_key(id)
            }
            _ => false,
        }
    }
}

fn chunk_is_empty(block: &acp::ContentBlock) -> bool {
    match block {
        acp::ContentBlock::Text(text) => text.text.is_empty(),
        acp::ContentBlock::Image(_) | acp::ContentBlock::Audio(_) => false,
        acp::ContentBlock::ResourceLink(link) => link.name.is_empty() && link.uri.is_empty(),
        acp::ContentBlock::Resource(resource) => match &resource.resource {
            acp::EmbeddedResourceResource::TextResourceContents(text) => text.text.is_empty(),
            _ => true,
        },
        _ => true,
    }
}

fn binary_image_read_target(event: &AgentEvent, cwd: &Path) -> Option<(PathBuf, String)> {
    let AgentEvent::ItemCompleted(ThreadItem {
        content:
            ItemContent::ToolCall {
                image_reads,
                output,
                status: ItemStatus::Completed,
                family,
                ..
            },
        ..
    }) = event
    else {
        return None;
    };
    if !image_reads.is_empty() {
        return None;
    }
    let Some(crate::ToolFamily::Read { path, .. }) = family.as_deref() else {
        return None;
    };
    if path.is_empty() {
        return None;
    }
    let mime = output
        .as_deref()?
        .trim()
        .strip_prefix("Showing binary file of type ")?
        .trim();
    mime.starts_with("image/")
        .then(|| (cwd.join(path), mime.to_owned()))
}

pub(super) fn read_image_file(path: &Path, declared_mime: Option<&str>) -> Option<Attachment> {
    crate::tool_output::read_image_file(path, declared_mime, "antigravity")
}

fn tool_error_summary(
    content: Option<&[acp::ToolCallContent]>,
    raw_output: Option<&Value>,
) -> Option<String> {
    if let Some(blocks) = content {
        let parts: Vec<String> = blocks
            .iter()
            .filter_map(|item| match item {
                acp::ToolCallContent::Content(block) => match &block.content {
                    acp::ContentBlock::Text(text) if !text.text.trim().is_empty() => {
                        Some(text.text.trim().to_owned())
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        if !parts.is_empty() {
            return Some(parts.join("\n"));
        }
    }
    raw_output.and_then(|raw| match raw.as_str() {
        Some(text) if !text.trim().is_empty() => Some(text.trim().to_owned()),
        None if !raw.is_null() => Some(raw.to_string()),
        _ => None,
    })
}

pub(crate) fn inline_command(command: &acp::AvailableCommand) -> bool {
    !matches!(command.name.as_str(), "compact" | "usage" | "swarm")
}

impl Dialect for Antigravity {
    fn name(&self) -> &str {
        "Antigravity"
    }

    fn launch(&self, opts: &SessionOptions) -> Result<Launch, AgentError> {
        let program = crate::resolve_binary(opts.binary_path.as_deref(), "agy")?;
        let mode_id = acp_session::mode_option_id(ProviderKind::Antigravity);
        let full_access = opts.option_selections.iter().any(|selection| {
            selection.id == mode_id
                && selection.value.as_str() == Some(crate::ANTIGRAVITY_FULL_ACCESS_MODE)
        });
        let args = launch_args(!opts.mcp_servers.is_empty(), full_access, &opts.extra_args);
        Ok(Launch {
            program,
            args,
            env: Vec::new(),
            client_meta: None,
        })
    }

    fn launch_option_override(&self, launch: &Launch) -> Option<(String, Value)> {
        launch
            .args
            .iter()
            .any(|arg| arg == "--dangerously-skip-permissions")
            .then(|| {
                (
                    acp_session::mode_option_id(ProviderKind::Antigravity).to_owned(),
                    json!(crate::ANTIGRAVITY_FULL_ACCESS_MODE),
                )
            })
    }

    fn accepts_http_mcp(&self, _init: &acp::InitializeResponse) -> bool {
        true
    }

    async fn establish(&self, setup: &Setup<'_>) -> Result<Established, AgentError> {
        let opts = setup.opts;
        let mcp_servers = setup.mcp_servers().await;
        let mut known_servers: Vec<String> = opts
            .mcp_servers
            .iter()
            .map(|server| server.name.clone())
            .collect();
        let launch_env = opts.launch_env.clone();
        if let Some(Ok(native)) = crate::process::unblock(move || {
            crate::native_mcp::servers(ProviderKind::Antigravity, None, &launch_env)
        })
        .await
        {
            for server in native {
                if !known_servers.contains(&server.name) {
                    known_servers.push(server.name);
                }
            }
        }
        *self.mcp_servers.lock_recover() = known_servers;
        let eager_mcp_servers: Vec<String> = opts
            .mcp_servers
            .iter()
            .map(|server| server.name.clone())
            .collect();
        let meta = session_meta(setup.init, opts.instructions.as_deref(), &eager_mcp_servers);
        if !appends_instructions(setup.init)
            && opts
                .instructions
                .as_deref()
                .is_some_and(|text| !text.trim().is_empty())
        {
            setup
                .warn(
                    "This Antigravity version takes no appended session instructions, so Tcode's instructions for its tools were not given to the model"
                        .into(),
                )
                .await;
        }
        let resumed_id = setup.resume_id(&["session_id"]);
        let resumed = resumed_id.is_some();
        let (established_session, anew) = if let Some(session_id) = resumed_id {
            let sid = acp::SessionId::new(session_id);
            let reattached = sign_in_and_retry(setup.connection, || async {
                setup
                    .reattach(&sid, &mcp_servers, meta.as_ref())
                    .await
                    .transpose()
            })
            .await;
            if matches!(&reattached, Err(err) if is_auth_required(err)) {
                return Err(signed_out());
            }
            let reattached = reattached.transpose();
            setup
                .finish_reattach(sid, reattached, "antigravity", || {
                    "Antigravity could not resume the previous conversation; starting a new one"
                        .into()
                })
                .await
        } else {
            (None, false)
        };

        let (session_id, modes, config_options) = match established_session {
            Some(session) => session,
            None => {
                let new = sign_in_and_retry(setup.connection, || async {
                    let mut request = acp::NewSessionRequest::new(opts.cwd.clone())
                        .mcp_servers(mcp_servers.clone());
                    if let Some(meta) = &meta {
                        request = request.meta(meta.clone());
                    }
                    setup.connection.call(request).await
                })
                .await
                .map_err(|err| {
                    if is_auth_required(&err) {
                        signed_out()
                    } else {
                        AgentError::Protocol(format!(
                            "Antigravity could not start a session: {}",
                            describe(&err)
                        ))
                    }
                })?;
                (new.session_id, new.modes, new.config_options)
            }
        };

        let mut config_options = config_options.unwrap_or_default();
        if opts.model.is_some() && !offers_models(&config_options) {
            return Err(models_not_loaded());
        }
        setup.adopt(modes.as_ref(), Some(&config_options));
        if let Some((option_id, model)) = model_to_write(&config_options, opts.model.as_deref())
            && let Some(written) = setup.write_model(&session_id, option_id, &model).await
        {
            config_options = written;
        }
        setup
            .restore_options(&session_id, modes.as_ref(), &config_options)
            .await;

        let mut watched_record = None;
        if let Some(state_dir) = state_dirs(&opts.launch_env).into_iter().next() {
            let path = record::path(&state_dir, &session_id.0);
            let transcript = record::transcript_path(&state_dir, &session_id.0);
            watched_record = Some(watchdog::Record {
                state_dir: state_dir.clone(),
                session_id: session_id.0.to_string(),
                steps: path.clone(),
                transcript: transcript.clone(),
            });
            let initial_model = opts.model.clone().or_else(|| {
                crate::acp_session::model_config_option(&config_options).and_then(|option| {
                    match &option.kind {
                        acp::SessionConfigKind::Select(select) => {
                            Some(select.current_value.0.to_string())
                        }
                        _ => None,
                    }
                })
            });
            let (seen, model_tailer) = {
                let path = path.clone();
                let seed_db = resumed && !anew;
                crate::process::unblock(move || {
                    let seen = if seed_db {
                        record::last_step(&path).map(|step| step.index)
                    } else {
                        Some(-1)
                    };
                    let tailer = record::ParentModelTailer::open(transcript, initial_model);
                    (seen, tailer)
                })
                .await
            };
            *self.record.lock_recover() = Some(SessionRecord {
                path,
                transcript: record::transcript_path(&state_dir, &session_id.0),
            });
            *self.model_tailer.lock_recover() = Some(model_tailer);
            self.proactive.lock_recover().seen = seen;

            let (tx, rx) = smol::channel::unbounded();
            *self.watcher.lock_recover() = Some(tx);
            let watcher = subagents::run_watcher(subagents::WatcherContext {
                state_dir,
                session_id: session_id.0.to_string(),
                parent_cwd: opts.cwd.clone(),
                acp_state: setup.state.clone(),
                proactive: self.proactive.clone(),
                models: self.models.clone(),
                mcp_servers: self.mcp_servers.clone(),
                events: setup.events.clone(),
                controls: rx,
                clock: opts.clock.clone(),
            });
            if let Err(err) = setup.connection.spawn(async move {
                watcher.await;
                Ok(())
            }) {
                log::warn!(
                    "antigravity: could not follow the session's subagents: {}",
                    describe(&err)
                );
            }
        }

        *self.clock.lock_recover() = Some(opts.clock.clone());
        *self.launched_as.lock_recover() = Some(Invocation {
            binary: opts.binary_path.clone(),
            env: opts.launch_env.clone(),
            extra_args: opts.extra_args.clone(),
        });
        let watchdog = watchdog::run(
            self.watchdog.clone(),
            setup.state.clone(),
            self.proactive.clone(),
            setup.events.clone(),
            opts.processes.clone(),
            opts.clock.clone(),
            watched_record,
        );
        if let Err(err) = setup.connection.spawn(async move {
            watchdog.await;
            Ok(())
        }) {
            log::warn!(
                "antigravity: could not watch the session for a silent turn: {}",
                describe(&err)
            );
        }

        Ok(Established {
            resume: ResumeCursor(json!({
                "session_id": session_id.0.to_string(),
            })),
            session_id,
            anew,
        })
    }

    fn session_update(
        &self,
        state: &mut State,
        notification: acp::SessionNotification,
    ) -> Vec<AgentEvent> {
        if state.loading() {
            return Vec::new();
        }
        if let Some(clock) = self.clock.lock_recover().as_ref() {
            self.watchdog.hear(clock.now());
        }
        if let acp::SessionUpdate::ToolCall(acp::ToolCall { tool_call_id, .. })
        | acp::SessionUpdate::ToolCallUpdate(acp::ToolCallUpdate { tool_call_id, .. }) =
            &notification.update
            && subagents::forwarded_from_child(&tool_call_id.0, &notification.session_id.0)
        {
            return Vec::new();
        }
        self.models.hear(&notification.update);

        let mut events = Vec::new();
        if self.starts_proactive_turn(state, &notification.update) {
            let turn_id = format!("proactive-{}", uuid::Uuid::new_v4());
            let mut tracker = self.proactive.lock_recover();
            let since = tracker.seen;
            tracker.active = Some(subagents::ActiveProactive {
                turn_id: turn_id.clone(),
                since,
                usage_seen: false,
            });
            drop(tracker);
            events.extend(state.begin_agent_turn(&turn_id));
        }

        match &notification.update {
            acp::SessionUpdate::ToolCall(call) => {
                let served = self.poll_served_models();
                if !served.is_empty() {
                    events.extend(state.flush_text());
                    events.extend(served);
                }
                if let Some(spawn) = subagents::parse_spawn(call) {
                    events.extend(state.flush_text());
                    if call.status == acp::ToolCallStatus::Failed {
                        let summary =
                            tool_error_summary(Some(&call.content), call.raw_output.as_ref());
                        events.push(AgentEvent::ItemCompleted(
                            spawn.item(ItemStatus::Failed, summary),
                        ));
                    } else {
                        events.extend(subagents::spawn_events(&spawn));
                        let tool_call_id = spawn.tool_call_id.clone();
                        self.spawned_subagents
                            .lock_recover()
                            .insert(tool_call_id.clone(), spawn.clone());
                        self.send_watcher(subagents::WatcherCommand::Spawned(spawn));
                        if call.status == acp::ToolCallStatus::Completed
                            && let Some(ack) = subagents::parse_spawn_ack(
                                Some(&call.content),
                                call.raw_output.as_ref(),
                            )
                        {
                            self.send_watcher(subagents::WatcherCommand::SpawnBound {
                                tool_call_id,
                                ack,
                            });
                        }
                    }
                    return events;
                }
                if let Some(active) = self.proactive.lock_recover().active.as_mut() {
                    active.usage_seen = false;
                }
                if call.status != acp::ToolCallStatus::Failed
                    && let Some(plan_call) = PlanModeCall::from_tool_call(call)
                {
                    events.extend(state.flush_text());
                    let id = call.tool_call_id.0.to_string();
                    let item = ThreadItem::new(id.clone(), plan_call.item_content());
                    if call.status == acp::ToolCallStatus::Completed {
                        events.push(AgentEvent::ItemCompleted(item));
                    } else {
                        self.plan_mode_calls.lock_recover().insert(id, plan_call);
                        events.push(AgentEvent::ItemStarted(item));
                    }
                    return events;
                }
                if let Some((recipient, message)) = subagents::parse_send_message(call) {
                    self.send_watcher(subagents::WatcherCommand::MessageSent {
                        recipient,
                        message,
                    });
                } else if subagents::is_manage_subagents(call) {
                    self.send_watcher(subagents::WatcherCommand::Wake);
                }
            }
            acp::SessionUpdate::ToolCallUpdate(update) => {
                let id = update.tool_call_id.0.as_ref();
                let spawn = self.spawned_subagents.lock_recover().get(id).cloned();
                if let Some(spawn) = spawn {
                    if update.fields.status == Some(acp::ToolCallStatus::Failed) {
                        self.spawned_subagents.lock_recover().remove(id);
                        self.send_watcher(subagents::WatcherCommand::SpawnFailed(id.to_owned()));
                        let summary = tool_error_summary(
                            update.fields.content.as_deref(),
                            update.fields.raw_output.as_ref(),
                        );
                        events.push(AgentEvent::ItemCompleted(
                            spawn.item(ItemStatus::Failed, summary),
                        ));
                    } else if update.fields.status == Some(acp::ToolCallStatus::Completed)
                        && let Some(ack) = subagents::parse_spawn_ack(
                            update.fields.content.as_deref(),
                            update.fields.raw_output.as_ref(),
                        )
                    {
                        self.send_watcher(subagents::WatcherCommand::SpawnBound {
                            tool_call_id: spawn.tool_call_id,
                            ack,
                        });
                    }
                    return events;
                }
                let plan_update = {
                    let mut calls = self.plan_mode_calls.lock_recover();
                    if let Some(plan_call) = calls.get_mut(id) {
                        plan_call.apply_raw_input(update.fields.raw_input.as_ref());
                        let snapshot = plan_call.clone();
                        if matches!(
                            update.fields.status,
                            Some(acp::ToolCallStatus::Completed | acp::ToolCallStatus::Failed)
                        ) {
                            calls.remove(id);
                        }
                        Some(snapshot)
                    } else {
                        None
                    }
                };
                if let Some(plan_call) = plan_update {
                    events.extend(state.flush_text());
                    let item_id = id.to_owned();
                    let event = match update.fields.status {
                        Some(acp::ToolCallStatus::Failed) => {
                            let summary = tool_error_summary(
                                update.fields.content.as_deref(),
                                update.fields.raw_output.as_ref(),
                            );
                            AgentEvent::ItemCompleted(ThreadItem::new(
                                item_id,
                                plan_call.failed_tool_call(summary),
                            ))
                        }
                        Some(acp::ToolCallStatus::Completed) => AgentEvent::ItemCompleted(
                            ThreadItem::new(item_id, plan_call.item_content()),
                        ),
                        _ => AgentEvent::ItemUpdated(ThreadItem::new(
                            item_id,
                            plan_call.item_content(),
                        )),
                    };
                    events.push(event);
                    return events;
                }
                if state.tool_title(id).and_then(titled_tool) == Some("manage_subagents") {
                    self.send_watcher(subagents::WatcherCommand::Wake);
                }
            }
            _ => {}
        }

        let is_usage_update = matches!(notification.update, acp::SessionUpdate::UsageUpdate(_));
        let settled_tool_id = match &notification.update {
            acp::SessionUpdate::ToolCall(call)
                if matches!(
                    call.status,
                    acp::ToolCallStatus::Completed | acp::ToolCallStatus::Failed
                ) =>
            {
                Some(call.tool_call_id.0.to_string())
            }
            acp::SessionUpdate::ToolCallUpdate(update)
                if matches!(
                    update.fields.status,
                    Some(acp::ToolCallStatus::Completed | acp::ToolCallStatus::Failed)
                ) =>
            {
                Some(update.tool_call_id.0.to_string())
            }
            _ => None,
        };
        events.extend(
            state.apply_update_with(notification.update, |title, meta, raw_input| {
                self.tool_name(title, meta, raw_input)
            }),
        );

        if let Some(tool_id) = settled_tool_id {
            let mut tracker = self.proactive.lock_recover();
            events.extend(tracker.settle_backgrounded_tool(&tool_id));
        }

        if is_usage_update {
            let served = self.poll_served_models();
            if !served.is_empty() {
                events.extend(state.flush_text());
                events.extend(served);
            }
            let mut tracker = self.proactive.lock_recover();
            if let Some(active) = tracker.active.as_mut() {
                active.usage_seen = true;
                drop(tracker);
                self.send_watcher(subagents::WatcherCommand::Wake);
            }
        }

        events
    }

    async fn enrich_events(&self, cwd: &Path, events: &mut [AgentEvent]) {
        for event in events {
            let Some((path, mime)) = binary_image_read_target(event, cwd) else {
                continue;
            };
            if let Some(image) =
                crate::process::unblock(move || read_image_file(&path, Some(&mime))).await
                && let AgentEvent::ItemCompleted(ThreadItem {
                    content: ItemContent::ToolCall { image_reads, .. },
                    ..
                }) = event
            {
                image_reads.push(image);
            }
        }
    }

    fn tool_name(
        &self,
        title: &str,
        _meta: Option<&acp::Meta>,
        raw_input: Option<&Value>,
    ) -> Option<String> {
        if title.starts_with("MCP Tool ") {
            return raw_input.and_then(proxied_mcp_tool);
        }
        let servers = self.mcp_servers.lock_recover();
        normalize_mcp_tool_name(title, &servers)
    }

    fn turn_end(
        &self,
        state: &mut State,
        result: Result<acp::PromptResponse, agent_client_protocol::Error>,
    ) -> TurnEnd {
        let (mut status, mut message) = prompt_status(&result);
        let rec = self.session_record();
        let last = rec.as_ref().and_then(|rec| record::last_step(&rec.path));
        {
            let mut tracker = self.proactive.lock_recover();
            tracker.active = None;
            if let Some(last) = last {
                if last.error
                    && status != crate::TurnStatus::Interrupted
                    && let Some(seen) = tracker.seen
                    && last.index > seen
                {
                    status = crate::TurnStatus::Failed;
                    let said = rec
                        .as_ref()
                        .and_then(|rec| record::error_text(&rec.transcript, Some(seen)));
                    if let Some(said) = &said {
                        self.models.read(said);
                    }
                    message = said.or(message);
                }
                tracker.seen = Some(last.index);
            }
        }
        TurnEnd {
            status,
            message,
            usage: acp_session::merge_prompt_usage(state, result.as_ref().ok(), false),
        }
    }

    async fn usage_limit_reset(
        &self,
        _connection: &Connection,
        model: Option<String>,
    ) -> Option<u64> {
        let model = model?;
        let invocation = self.launched_as.lock_recover().clone()?;
        match read_usage(invocation.binary, invocation.env).await {
            Ok(usage) => spent_allowance_reset(&usage, &model),
            Err(err) => {
                log::debug!("Antigravity usage unavailable: {err}");
                None
            }
        }
    }

    fn before_turn_complete(
        &self,
        state: &State,
        turn_id: &str,
        status: crate::TurnStatus,
    ) -> Vec<AgentEvent> {
        let mut events = self
            .proactive
            .lock_recover()
            .background_open_tools(state, turn_id, status);
        events.extend(self.models.turn_ended(status));
        events
    }

    fn on_interrupt(&self, state: &mut State) -> Vec<AgentEvent> {
        let active_turn_id = {
            let mut tracker = self.proactive.lock_recover();
            let Some(turn_id) = tracker
                .active
                .as_ref()
                .filter(|active| state.turn() == Some(active.turn_id.as_str()))
                .map(|active| active.turn_id.clone())
            else {
                return Vec::new();
            };
            tracker.active = None;
            Some(turn_id)
        };
        let Some(turn_id) = active_turn_id else {
            return Vec::new();
        };
        self.send_watcher(subagents::WatcherCommand::SyncSeen);
        state.end_turn(
            &turn_id,
            TurnEnd {
                status: crate::TurnStatus::Interrupted,
                message: None,
                usage: state.usage(),
            },
        )
    }

    async fn steer(
        &self,
        session: &Session,
        session_id: &acp::SessionId,
        request_id: String,
        text: String,
        attachments: Vec<Attachment>,
    ) {
        if session.steer_prompt(session_id, &text, &attachments) {
            self.proactive.lock_recover().active = None;
            session.emit(AgentEvent::SteerAccepted { request_id }).await;
        } else {
            session.emit(AgentEvent::SteerRejected { request_id }).await;
        }
    }

    fn owned_config_options(&self) -> &'static [&'static str] {
        &[acp_session::MODEL_OPTION_ID]
    }

    async fn side_question(
        self: Arc<Self>,
        session: Session,
        session_id: acp::SessionId,
        question: String,
    ) -> Result<crate::SideAnswer, String> {
        let invocation = self
            .launched_as
            .lock_recover()
            .clone()
            .ok_or("Antigravity has no active session.")?;
        side_question::ask(
            invocation,
            session_id,
            session.with_state(|state| state.model_settings()),
            question,
        )
        .await
        .map_err(|error| error.to_string())
    }

    fn form_elicitation(&self) -> bool {
        true
    }

    fn handles_request(&self, method: &str) -> bool {
        method == questions::METHOD
    }

    async fn request(
        &self,
        session: Session,
        _method: String,
        params: Value,
    ) -> Result<Value, agent_client_protocol::Error> {
        let form = questions::Form::parse(&params)
            .ok_or_else(agent_client_protocol::Error::invalid_params)?;
        let answers = session.ask_user(form.questions.clone()).await;
        let (reply, unsent) = form.reply(answers);
        if !unsent.is_empty() {
            session
                .emit(AgentEvent::Warning {
                    message: format!(
                        "Antigravity's form takes no such answer; what was typed for {} was not sent.",
                        unsent.join(", ")
                    ),
                })
                .await;
        }
        Ok(reply)
    }

    fn on_close(&self) {
        if let Some(tx) = self.watcher.lock_recover().take() {
            let _ = tx.try_send(subagents::WatcherCommand::Close);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use crate::{assert_any_ev, assert_ev, extract_ev};

    fn open_with_replies(
        resume: bool,
        replies: Vec<(&str, Value)>,
    ) -> Result<acp::SessionId, AgentError> {
        use agent_client_protocol as sdk;
        use smol::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use smol::stream::StreamExt;
        smol::block_on(async {
            let listener = smol::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let client = smol::net::TcpStream::connect(listener.local_addr().unwrap())
                .await
                .unwrap();
            let (mut agent, _) = listener.accept().await.unwrap();
            let mut requests = BufReader::new(agent.clone()).lines();
            let mut replies = replies.into_iter();
            let server = async {
                while let Some(line) = requests.next().await {
                    let request: Value = serde_json::from_str(&line.unwrap()).unwrap();
                    let (method, mut reply) = replies.next().expect("unexpected extra request");
                    assert_eq!(request["method"], method);
                    if method == "session/load" {
                        assert_eq!(request["params"]["sessionId"], "previous");
                    }
                    if method == "authenticate" {
                        assert_eq!(request["params"]["methodId"], "gemini-api-key");
                    }
                    reply["jsonrpc"] = json!("2.0");
                    reply["id"] = request["id"].clone();
                    agent
                        .write_all(format!("{reply}\n").as_bytes())
                        .await
                        .unwrap();
                }
                smol::future::pending().await
            };
            let open = sdk::Client.v1().name("agy-test").connect_with(
                sdk::ByteStreams::new(client.clone(), client),
                async |connection| {
                    Ok(if resume {
                        Setup::test_resume(
                            &connection,
                            Antigravity::default(),
                            ProviderKind::Antigravity,
                            "previous",
                        )
                        .await
                        .map(|s| s.session_id)
                    } else {
                        create_session(&connection, &std::env::temp_dir())
                            .await
                            .map(|s| s.session_id)
                    })
                },
            );
            let result = smol::future::or(open, server).await.unwrap();
            assert!(replies.next().is_none());
            result
        })
    }

    #[test]
    fn session_retries_once_after_key_sign_in_or_oauth_recovery() {
        let required = json!({"error":{"code":-32000,"message":"Authentication required"}});
        let missing = json!({"error":{"code":-32603,"message":"No API key"}});
        for auth in [missing.clone(), json!({"result":{}})] {
            let session = open_with_replies(
                false,
                vec![
                    ("session/new", required.clone()),
                    ("authenticate", auth),
                    ("session/new", json!({"result":{"sessionId":"recovered"}})),
                ],
            )
            .unwrap();
            assert_eq!(session.0.as_ref(), "recovered");
        }
        let Err(AgentError::SignedOut(message)) = open_with_replies(
            false,
            vec![
                ("session/new", required.clone()),
                ("authenticate", missing),
                ("session/new", required),
            ],
        ) else {
            panic!("expected sign-in guidance")
        };
        assert!(message.contains("network") && message.contains("GEMINI_API_KEY"));
    }

    #[test]
    fn resuming_after_an_auth_challenge_never_starts_a_fresh_session() {
        let required = json!({"error":{"code":-32000,"message":"Authentication required"}});
        let resume = |reply| {
            open_with_replies(
                true,
                vec![
                    ("session/load", required.clone()),
                    (
                        "authenticate",
                        json!({"error":{"code":-32603,"message":"No API key"}}),
                    ),
                    ("session/load", reply),
                ],
            )
        };
        assert_eq!(resume(json!({"result":{}})).unwrap().0.as_ref(), "previous");
        assert!(matches!(
            resume(required.clone()),
            Err(AgentError::SignedOut(_))
        ));
    }

    #[test]
    fn session_protocol_errors_do_not_trigger_authentication() {
        let invalid = json!({"error":{"code":-32602,"message":"invalid cwd"}});
        for mut replies in [
            vec![],
            vec![
                (
                    "session/new",
                    json!({"error":{"code":-32000,"message":"Authentication required"}}),
                ),
                ("authenticate", json!({"result":{}})),
            ],
        ] {
            replies.push(("session/new", invalid.clone()));
            assert!(
                matches!(open_with_replies(false, replies), Err(AgentError::Protocol(message)) if message.contains("invalid cwd"))
            );
        }
    }

    fn notif(update: &str) -> acp::SessionNotification {
        let update: Value = serde_json::from_str(update).unwrap();
        serde_json::from_value(json!({"sessionId": "session-1", "update": update})).unwrap()
    }

    fn update(dialect: &Antigravity, state: &mut State, json: &str) -> Vec<AgentEvent> {
        dialect.session_update(state, notif(json))
    }

    #[test]
    fn a_signed_out_agy_is_asked_for_its_file_sign_in_unless_the_user_chose_one() {
        let env = |pairs: &[(&str, &str)]| LaunchEnv {
            env: pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
            home: None,
        };
        let signed_out = Err::<(), _>(signed_out());

        assert_eq!(
            file_sign_in_after(&signed_out, env(&[("FOO", "bar")]), None),
            Some(env(&[
                ("FOO", "bar"),
                ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1")
            ]))
        );
        for chosen in ["0", "1"] {
            let chosen = Some(PathBuf::from(chosen));
            assert_eq!(file_sign_in_after(&signed_out, env(&[]), chosen), None);
        }
        let offline = Err::<(), _>(AgentError::Protocol("offline".into()));
        for answer in [Ok(()), offline] {
            assert_eq!(file_sign_in_after(&answer, env(&[]), None), None);
        }
    }

    fn started_state() -> (Antigravity, State) {
        let mut state = State::new(ProviderKind::Antigravity, PathBuf::from("/repo"));
        let _ = state.begin_agent_turn("turn-1");
        (Antigravity::default(), state)
    }

    #[test]
    fn launch_args_pass_process_per_session_and_full_access_without_duplicates() {
        for (pps, full, extra, expected) in [
            (false, false, &[][..], &["acp"][..]),
            (true, false, &[][..], &["acp", "--process-per-session"][..]),
            (
                false,
                true,
                &[][..],
                &["acp", "--dangerously-skip-permissions"][..],
            ),
            (
                true,
                true,
                &["--sandbox"][..],
                &[
                    "acp",
                    "--process-per-session",
                    "--dangerously-skip-permissions",
                    "--sandbox",
                ][..],
            ),
            (
                true,
                true,
                &[
                    "--process-per-session",
                    "--dangerously-skip-permissions",
                    "--sandbox",
                ][..],
                &[
                    "acp",
                    "--process-per-session",
                    "--dangerously-skip-permissions",
                    "--sandbox",
                ][..],
            ),
        ] {
            let extra: Vec<String> = extra.iter().map(|s| (*s).into()).collect();
            assert_eq!(launch_args(pps, full, &extra), expected);
        }
    }

    #[test]
    fn session_meta_appends_instructions_when_advertised_and_names_tcode_servers_eager() {
        let advertised: acp::InitializeResponse = serde_json::from_str(
            r#"{"protocolVersion":1,"agentCapabilities":{"_meta":{"antigravity":{"tier":true,"systemPrompt":{"append":true}}}}}"#,
        )
        .unwrap();
        let unadvertised: acp::InitializeResponse =
            serde_json::from_str(r#"{"protocolVersion":1,"agentCapabilities":{}}"#).unwrap();
        let servers = ["tcode_control".to_owned(), "tcode_visualize".to_owned()];
        assert_eq!(
            session_meta(&advertised, Some("Use project conventions."), &servers)
                .unwrap()
                .get("antigravity"),
            Some(&json!({
                "systemPrompt": {"append": "Use project conventions."},
                "eagerMcpServers": ["tcode_control", "tcode_visualize"]
            }))
        );
        assert_eq!(
            session_meta(&unadvertised, Some("Use project conventions."), &servers)
                .unwrap()
                .get("antigravity"),
            Some(&json!({"eagerMcpServers": ["tcode_control", "tcode_visualize"]}))
        );
        assert!(session_meta(&advertised, Some("   "), &[]).is_none());
        assert!(session_meta(&unadvertised, Some("Use project conventions."), &[]).is_none());
    }

    #[test]
    fn turn_end_reports_usage_advances_seen_and_says_what_an_error_step_said() {
        let dir = TempDir::new("agy-turn-end");
        let db = dir.path().join("session.db");
        record::write_steps_db(&db, &[(0, 14, 3), (1, 15, 3)]);

        let dialect = Antigravity::default();
        let transcript = dir.path().join("transcript.jsonl");
        *dialect.record.lock().unwrap() = Some(SessionRecord {
            path: db.clone(),
            transcript: transcript.clone(),
        });
        let mut state = State::new(ProviderKind::Antigravity, PathBuf::from("/repo"));
        let response: acp::PromptResponse = serde_json::from_str(
            r#"{"stopReason":"end_turn","usage":{"inputTokens":2236,"cachedReadTokens":12568,"outputTokens":32,"totalTokens":14836}}"#,
        )
        .unwrap();
        let end = dialect.turn_end(&mut state, Ok(response));
        let usage = end.usage.expect("turn usage");
        assert_eq!(
            (usage.turn_processed_tokens, usage.total_processed_tokens),
            (Some(14836), None)
        );
        assert_eq!(dialect.proactive.lock().unwrap().seen, Some(1));

        record::write_steps_db(&db, &[(0, 14, 3), (1, 15, 3), (2, 15, 3)]);
        let cancelled: acp::PromptResponse =
            serde_json::from_str(r#"{"stopReason":"cancelled"}"#).unwrap();
        assert_eq!(
            dialect.turn_end(&mut state, Ok(cancelled)).status,
            crate::TurnStatus::Interrupted
        );
        assert_eq!(dialect.proactive.lock().unwrap().seen, Some(2));

        record::write_steps_db(
            &db,
            &[(0, 14, 3), (1, 15, 3), (2, 15, 3), (3, 14, 3), (4, 17, 3)],
        );
        std::fs::write(
            &transcript,
            r#"{"step_index":4,"type":"ERROR_MESSAGE","status":"DONE","error":"RESOURCE_EXHAUSTED (code 429): the weekly limit is used up"}"#,
        )
        .unwrap();
        let refused: acp::PromptResponse =
            serde_json::from_str(r#"{"stopReason":"refusal"}"#).unwrap();
        let end = dialect.turn_end(&mut state, Ok(refused));
        assert_eq!(end.status, crate::TurnStatus::Failed);
        assert_eq!(
            end.message.as_deref(),
            Some("RESOURCE_EXHAUSTED (code 429): the weekly limit is used up")
        );
    }

    /// Shape: agy 1.5.20 to 1.5.25 as quoted in google-antigravity/antigravity-cli#2092 and #2304;
    /// the turn answers `end_turn` and its record ends on an error step (type 17).
    #[test]
    fn a_turn_that_fails_on_an_unknown_model_says_the_models_are_lost() {
        let dir = TempDir::new("agy-models-lost");
        let db = dir.path().join("session.db");
        let (dialect, mut state) = started_state();
        *dialect.record.lock().unwrap() = Some(SessionRecord {
            path: db.clone(),
            transcript: dir.path().join("transcript.jsonl"),
        });
        dialect.proactive.lock().unwrap().seen = Some(0);
        let said = r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"failed to construct executor: unknown model key MODEL_PLACEHOLDER_M1: model not found"}}"#;
        let mut end = |steps: &[(i64, i64, i64)]| {
            record::write_steps_db(&db, steps);
            let _ = update(&dialect, &mut state, said);
            let response = serde_json::from_str(r#"{"stopReason":"end_turn"}"#).unwrap();
            let end = dialect.turn_end(&mut state, Ok(response));
            dialect
                .before_turn_complete(&state, "turn-1", end.status)
                .into_iter()
                .find_map(|event| match event {
                    AgentEvent::ModelsLost { progressed } => Some(progressed),
                    _ => None,
                })
        };

        assert_eq!(end(&[(0, 14, 3), (1, 17, 3)]), Some(false));
        assert_eq!(end(&[(0, 14, 3), (1, 17, 3), (2, 15, 3)]), None);
        assert_eq!(
            end(&[(0, 14, 3), (1, 17, 3), (2, 15, 3), (3, 17, 3)]),
            Some(true)
        );
    }

    /// Shape: `configOptions` of agy 1.6.x; pingdotgg/t3code#48385 has a start without a network
    /// answer with none.
    #[test]
    fn a_session_is_told_its_model_even_when_it_shows_it_and_has_none_without_a_list() {
        let config = |options: Value| -> Vec<acp::SessionConfigOption> {
            serde_json::from_value(json!([{"id":"model","name":"Model","category":"model","type":"select","currentValue":"model-a","options":options}])).unwrap()
        };
        let loaded = config(json!([{"value":"model-a","name":"Model A"}]));
        assert!(offers_models(&loaded));
        assert!(!offers_models(&config(json!([]))));
        assert!(!offers_models(&[]));

        let written = |chosen| model_to_write(&loaded, chosen).map(|(_, model)| model);
        assert_eq!(written(Some("model-a")).as_deref(), Some("model-a"));
        assert_eq!(written(Some("model-b")).as_deref(), Some("model-b"));
        assert_eq!(written(None).as_deref(), Some("model-a"));
    }

    #[test]
    fn launch_option_override_matches_full_access_flag() {
        let dialect = Antigravity::default();
        let launch = |args: &[&str]| Launch {
            program: PathBuf::from("agy"),
            args: args.iter().map(|s| (*s).into()).collect(),
            env: Vec::new(),
            client_meta: None,
        };
        assert_eq!(dialect.launch_option_override(&launch(&["acp"])), None);
        assert_eq!(
            dialect.launch_option_override(&launch(&["acp", "--dangerously-skip-permissions"])),
            Some(("mode".into(), json!(crate::ANTIGRAVITY_FULL_ACCESS_MODE)))
        );
    }

    #[test]
    fn proactive_reply_opens_and_interrupts_cleanly() {
        let (dialect, mut state) = started_state();
        dialect.proactive.lock().unwrap().seen = Some(3);
        let _ = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call","toolCallId":"call_sched","title":"Run schedule","kind":"other","status":"in_progress"}"#,
        );
        assert!(dialect.on_interrupt(&mut state).is_empty());
        assert_eq!(state.turn(), Some("turn-1"));

        let _ = state.end_turn(
            "turn-1",
            TurnEnd {
                status: crate::TurnStatus::Completed,
                message: None,
                usage: None,
            },
        );
        assert_eq!(state.turn(), None);

        let sched_done = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call_update","toolCallId":"call_sched","status":"completed"}"#,
        );
        assert_ev!(sched_done.as_slice(), [AgentEvent::ItemCompleted(_)]);
        assert_eq!(state.turn(), None);

        let opened = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Timer fired!"}}"#,
        );
        assert_ev!(
            opened.as_slice(),
            [AgentEvent::TurnStarted { .. }, AgentEvent::Delta { .. }]
        );
        assert!(state.turn().is_some());

        let _ = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"usage_update","used":162,"size":1048576}"#,
        );
        assert!(
            dialect
                .proactive
                .lock()
                .unwrap()
                .active
                .as_ref()
                .is_some_and(|a| a.usage_seen)
        );
        assert_any_ev!(
            dialect.on_interrupt(&mut state),
            AgentEvent::TurnCompleted {
                status: crate::TurnStatus::Interrupted,
                ..
            }
        );
        assert_eq!(state.turn(), None);
        assert!(dialect.proactive.lock().unwrap().active.is_none());
    }

    #[test]
    fn invoke_subagent_maps_to_subagent_item_and_suppresses_spawn_ack() {
        let (dialect, mut state) = started_state();
        let started = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call","toolCallId":"call_sub","title":"Run invoke_subagent","kind":"other","status":"in_progress","rawInput":{"TypeName":"research","Role":"Explorer","Prompt":"Check README.md"}}"#,
        );
        assert_ev!(
            started.as_slice(),
            [
                AgentEvent::ItemStarted(ThreadItem {
                    id,
                    parent_item_id: None,
                    content: ItemContent::Subagent {
                        agent_type,
                        description,
                        status: ItemStatus::InProgress,
                        ..
                    }
                }),
                AgentEvent::ItemCompleted(ThreadItem {
                    parent_item_id: Some(parent),
                    content: ItemContent::UserMessage { text, .. },
                    ..
                })
            ] if id == "call_sub" && agent_type == "research" && description == "Explorer" && parent == "call_sub" && text == "Check README.md"
        );
        assert!(
            update(
                &dialect,
                &mut state,
                r#"{"sessionUpdate":"tool_call_update","toolCallId":"call_sub","status":"completed"}"#
            )
            .is_empty()
        );
    }

    #[test]
    fn model_options_extracts_thought_level_and_excludes_model_and_permission_mode() {
        let with_effort: Vec<acp::SessionConfigOption> = serde_json::from_str(
            r#"[{"id":"model","name":"Model","category":"model","type":"select","currentValue":"model-a","options":[{"value":"model-a","name":"Model A"},{"value":"model-b","name":"Model B"}]},{"id":"thought_level","name":"Thinking Level","category":"thought_level","type":"select","currentValue":"high","options":[{"value":"low","name":"Low"},{"value":"high","name":"High"},{"value":"xhigh","name":"Extra"}]},{"id":"mode","name":"Mode","category":"mode","type":"select","currentValue":"default","options":[{"value":"default","name":"Default"}]}]"#,
        )
        .unwrap();
        let extracted = model_options(&with_effort);
        assert_eq!(extracted.len(), 1);
        let (id, label, options, default_value, role) = extract_ev!(
            &extracted[0],
            OptionDescriptor::Select { id, label, options, default_value, role, .. } => (id, label, options, default_value, role)
        );
        assert_eq!(
            (id.as_str(), label.as_str(), *role, default_value.as_deref()),
            (
                crate::EFFORT_OPTION_ID,
                "Thinking Level",
                OptionRole::Effort,
                Some("high")
            )
        );
        let values: Vec<_> = options.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(values, ["low", "high", "xhigh"]);

        let without_effort: Vec<acp::SessionConfigOption> = serde_json::from_str(
            r#"[{"id":"model","name":"Model","category":"model","type":"select","currentValue":"model-b","options":[{"value":"model-b","name":"Model B"}]},{"id":"mode","name":"Mode","category":"mode","type":"select","currentValue":"default","options":[{"value":"default","name":"Default"}]}]"#,
        )
        .unwrap();
        assert!(model_options(&without_effort).is_empty());
    }

    /// A tool left `in_progress` when a turn completes (such as an `IsDaemon:
    /// true` command or a `schedule` timer) is marked backgrounded before the
    /// turn closes and drops from the count when its late completion arrives;
    /// an interrupted turn does not background it, and `ask_question` (which
    /// stays open waiting for the user's next turn) is never treated as a
    /// background task.
    #[test]
    fn open_tools_outliving_a_completed_turn_background_and_settle() {
        let (dialect, mut state) = started_state();
        let _ = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call","toolCallId":"call_daemon","title":"sleep 60","kind":"execute","status":"in_progress","rawInput":{"CommandLine":"sleep 60","IsDaemon":true}}"#,
        );
        let _ = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call","toolCallId":"call_ask","title":"Run ask_question","kind":"other","status":"in_progress"}"#,
        );
        assert!(
            dialect
                .before_turn_complete(&state, "turn-1", crate::TurnStatus::Interrupted)
                .is_empty()
        );
        let before = dialect.before_turn_complete(&state, "turn-1", crate::TurnStatus::Completed);
        assert_ev!(
            before.as_slice(),
            [
                AgentEvent::ItemBackgrounded {
                    item_id,
                    parent_item_id: None
                },
                AgentEvent::BackgroundTasksChanged { count: 1 }
            ] if item_id == "call_daemon"
        );
        let _ = state.end_turn(
            "turn-1",
            TurnEnd {
                status: crate::TurnStatus::Completed,
                message: None,
                usage: None,
            },
        );
        let settled = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call_update","toolCallId":"call_daemon","status":"completed"}"#,
        );
        assert_ev!(
            settled.as_slice(),
            [
                AgentEvent::ItemCompleted(_),
                AgentEvent::BackgroundTasksChanged { count: 0 }
            ]
        );
    }

    #[test]
    fn mcp_tool_titles_normalize_to_slashed_server_and_tool_names() {
        let (dialect, mut state) = started_state();
        *dialect.mcp_servers.lock().unwrap() = [
            "tcode_visualize",
            "tcode_control",
            "tcode_pull_requests",
            "my-docs",
        ]
        .map(Into::into)
        .to_vec();

        let started = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call","toolCallId":"call_vis","title":"Run mcp_tcode_visualize_visualize","kind":"other","status":"in_progress","rawInput":{"title":"Overview","html":"<div>ok</div>"}}"#,
        );
        assert_ev!(
            started.as_slice(),
            [AgentEvent::ItemStarted(ThreadItem { content: ItemContent::ToolCall { name, .. }, .. })] if name == "tcode_visualize/visualize"
        );
        let completed = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call_update","toolCallId":"call_vis","status":"completed","rawOutput":"{\"rendered\":true}"}"#,
        );
        assert_ev!(
            completed.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::ToolCall { name, .. }, .. })]
                if name == "tcode_visualize/visualize"
        );

        let servers = dialect.mcp_servers.lock().unwrap().clone();
        for (raw, expected) in [
            (
                "Run mcp_tcode_pull_requests_link_pull_request",
                Some("tcode_pull_requests/link_pull_request"),
            ),
            ("mcp_tcode_control_outline", Some("tcode_control/outline")),
            ("Run mcp_my_docs_search_pages", Some("my-docs/search_pages")),
            ("Run schedule", None),
            ("read_file", None),
        ] {
            assert_eq!(
                normalize_mcp_tool_name(raw, &servers).as_deref(),
                expected,
                "{raw}"
            );
        }
    }

    /// Shape: agy 1.5.26+ runs a lazily loaded MCP tool through `call_mcp_tool`, titled
    /// `MCP Tool <tool>` with `rawInput` `{ServerName, ToolName, Arguments}`, and titles a
    /// call it asks permission for `Run <tool>?` (pingdotgg/t3code `AntigravityAcpSupport.ts`).
    #[test]
    fn a_proxied_or_permission_titled_mcp_call_is_named_by_its_server_and_tool() {
        let (dialect, mut state) = started_state();
        *dialect.mcp_servers.lock().unwrap() = vec!["tcode_control".to_owned()];
        let proxied = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call","toolCallId":"call_docs","title":"MCP Tool search_pages","kind":"other","status":"in_progress","rawInput":{"ServerName":"my-docs","ToolName":"search_pages","Arguments":{"query":"release notes"}}}"#,
        );
        assert_ev!(
            proxied.as_slice(),
            [AgentEvent::ItemStarted(ThreadItem { content: ItemContent::ToolCall { name, .. }, .. })] if name == "my-docs/search_pages"
        );
        let asked = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call","toolCallId":"call_outline","title":"Run mcp_tcode_control_outline?","kind":"other","status":"pending","rawInput":{"thread_id":"self"}}"#,
        );
        assert_ev!(
            asked.as_slice(),
            [AgentEvent::ItemStarted(ThreadItem { content: ItemContent::ToolCall { name, .. }, .. })] if name == "tcode_control/outline"
        );
    }

    /// Shape: `agy acp` relays a subagent's tool calls on the parent session with
    /// `toolCallId` `<child conversation id>:<call id>` (pingdotgg/t3code
    /// `AntigravityProtocol.ts`, `antigravityChildToolSessionId`).
    #[test]
    fn a_subagents_relayed_tool_call_is_left_to_the_subagents_own_record() {
        let dialect = Antigravity::default();
        let mut state = State::new(ProviderKind::Antigravity, PathBuf::from("/repo"));
        for relayed in [
            r#"{"sessionUpdate":"tool_call","toolCallId":"7d2f0c1e-5a44-4c1b-9a3e-2f6b8d1c0a11:call_1","title":"Run read_file","kind":"read","status":"in_progress"}"#,
            r#"{"sessionUpdate":"tool_call_update","toolCallId":"7d2f0c1e-5a44-4c1b-9a3e-2f6b8d1c0a11:call_1","status":"completed"}"#,
        ] {
            assert!(update(&dialect, &mut state, relayed).is_empty());
        }
        assert!(state.turn().is_none());
        let own = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call","toolCallId":"call_2","title":"Run read_file","kind":"read","status":"in_progress"}"#,
        );
        assert_any_ev!(own, AgentEvent::ItemStarted(ThreadItem { id, .. }) if id == "call_2");
    }

    #[test]
    fn plan_mode_tools_map_to_plan_and_plan_mode_entered() {
        let (dialect, mut state) = started_state();
        let plan = "# Batch 1\n\n1. Update parser\n2. Run tests";
        let s = update(
            &dialect,
            &mut state,
            r##"{"sessionUpdate":"tool_call","toolCallId":"call_exit","title":"Run exit_plan_mode","kind":"other","status":"in_progress","rawInput":{"plan":"# Batch 1\n\n1. Update parser\n2. Run tests"}}"##,
        );
        assert_ev!(
            s.as_slice(),
            [AgentEvent::ItemStarted(ThreadItem { id, parent_item_id: None, content: ItemContent::Plan { markdown } })] if id == "call_exit" && markdown == plan
        );
        let c = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call_update","toolCallId":"call_exit","status":"completed","rawOutput":"Plan mode is off."}"#,
        );
        assert_ev!(
            c.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem { id, parent_item_id: None, content: ItemContent::Plan { markdown } })] if id == "call_exit" && markdown == plan
        );

        let reason = "Tests failed twice.\n1. Foo failed\n2. Bar panicked";
        let s = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call","toolCallId":"call_enter","title":"Run enter_plan_mode","kind":"other","status":"in_progress","rawInput":{"reason":"Tests failed twice.\n1. Foo failed\n2. Bar panicked"}}"#,
        );
        assert_ev!(
            s.as_slice(),
            [AgentEvent::ItemStarted(ThreadItem { id, parent_item_id: None, content: ItemContent::PlanModeEntered { reason: Some(text) } })] if id == "call_enter" && text == reason
        );
        let c = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call_update","toolCallId":"call_enter","status":"completed","rawOutput":"Plan mode is on."}"#,
        );
        assert_ev!(
            c.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem { id, parent_item_id: None, content: ItemContent::PlanModeEntered { reason: Some(text) } })] if id == "call_enter" && text == reason
        );

        let _ = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call","toolCallId":"call_enter_fail","title":"Run enter_plan_mode","kind":"other","status":"in_progress","rawInput":{"reason":"Re-plan"}}"#,
        );
        let f = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call_update","toolCallId":"call_enter_fail","status":"failed","rawOutput":"Already in plan mode"}"#,
        );
        assert_ev!(
            f.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem { id, content: ItemContent::ToolCall { name, status: ItemStatus::Failed, output: Some(output), .. }, .. })] if id == "call_enter_fail" && name == "enter_plan_mode" && output == "Already in plan mode"
        );
        let e = update(
            &dialect,
            &mut state,
            r#"{"sessionUpdate":"tool_call","toolCallId":"call_exit_empty","title":"Run exit_plan_mode","kind":"other","status":"completed","rawInput":{"plan":"   "}}"#,
        );
        assert_ev!(
            e.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem { id, content: ItemContent::ToolCall { .. }, .. })] if id == "call_exit_empty"
        );
    }

    #[test]
    fn read_file_image_captures_bytes_from_disk_and_skips_non_images() {
        use base64::Engine as _;

        const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEElEQVR4nGNgYPiPAw0pCQCpcD/BFMrqcwAAAABJRU5ErkJggg==";
        let dir = TempDir::new("agy-img-test");
        let png_path = dir.path().join("shot.png");
        let pdf_path = dir.path().join("doc.pdf");
        std::fs::write(
            &png_path,
            base64::engine::general_purpose::STANDARD
                .decode(PNG_B64)
                .unwrap(),
        )
        .unwrap();
        std::fs::write(&pdf_path, b"%PDF-1.4\n").unwrap();

        let dialect = Antigravity::default();
        let mut state = State::new(ProviderKind::Antigravity, dir.path().to_path_buf());
        let _ = state.begin_agent_turn("turn-1");
        let send = |state: &mut State, v: Value| {
            let n: acp::SessionNotification =
                serde_json::from_value(json!({"sessionId": "session-1", "update": v})).unwrap();
            let mut evs = dialect.session_update(state, n);
            smol::block_on(dialect.enrich_events(dir.path(), &mut evs));
            evs
        };

        let _ = send(
            &mut state,
            json!({"sessionUpdate":"tool_call","toolCallId":"call_img","title":"File shot.png","kind":"read","status":"in_progress","locations":[{"path":png_path}],"rawInput":{"Path":png_path}}),
        );
        let completed = send(
            &mut state,
            json!({"sessionUpdate":"tool_call_update","toolCallId":"call_img","status":"completed","rawOutput":"Showing binary file of type image/png","content":[{"type":"content","content":{"type":"text","text":"Showing binary file of type image/png"}}]}),
        );
        assert_ev!(
            completed.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem { id, content: ItemContent::ToolCall { image_reads, output: Some(output), family: Some(family), .. }, .. })]
                if id == "call_img" && output == "Showing binary file of type image/png" && matches!(family.as_ref(), crate::ToolFamily::Read { .. }) && image_reads.len() == 1 && image_reads[0].media_type == "image/png" && image_reads[0].data_base64 == PNG_B64
        );

        let inline = send(
            &mut state,
            json!({"sessionUpdate":"tool_call","toolCallId":"call_inline","title":"File shot.png","kind":"read","status":"completed","locations":[{"path":png_path}],"content":[{"type":"content","content":{"type":"text","text":"Showing binary file of type image/png"}},{"type":"content","content":{"type":"image","mimeType":"image/png","data":PNG_B64}}]}),
        );
        assert_ev!(
            inline.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::ToolCall { image_reads, .. }, .. })] if image_reads.len() == 1
        );

        let pdf = send(
            &mut state,
            json!({"sessionUpdate":"tool_call","toolCallId":"call_pdf","title":"File doc.pdf","kind":"read","status":"completed","locations":[{"path":pdf_path}],"rawOutput":"Showing binary file of type application/pdf","content":[{"type":"content","content":{"type":"text","text":"Showing binary file of type application/pdf"}}]}),
        );
        assert_ev!(
            pdf.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem { content: ItemContent::ToolCall { image_reads, .. }, .. })] if image_reads.is_empty()
        );
    }

    #[test]
    fn a_spent_allowance_is_the_one_the_model_draws_on() {
        let usage = json!({"status": "SUCCESS", "command": {"data": {"groups": [
            {"name": "Gemini Models", "buckets": [
                {"id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.0, "reset_time": "2026-01-08T00:00:00Z"},
                {"id": "gemini-5h", "window": "5h", "remaining_fraction": 0.0, "reset_time": "2026-01-02T03:00:00Z"}
            ]},
            {"name": "Claude and GPT models", "buckets": [
                {"id": "3p-weekly", "window": "weekly", "remaining_fraction": 0.5, "reset_time": "2026-01-08T00:00:00Z"}
            ]}
        ]}}});
        assert_eq!(
            spent_allowance_reset(&usage, "gemini-3.5-pro"),
            Some(1_767_830_400)
        );
        assert_eq!(spent_allowance_reset(&usage, "claude-opus"), None);
    }
}

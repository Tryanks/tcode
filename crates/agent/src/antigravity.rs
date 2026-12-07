//! Google Antigravity CLI (`agy`): `agy acp [--process-per-session] [flags]`,
//! an ACP agent with Antigravity's `_meta.antigravity` extensions, session
//! resumption, steering, and headless `/usage` quota queries.
//!
//! The protocol machinery is [`crate::acp_session`]; this module is
//! Antigravity's dialect.

pub(crate) mod plugins;
mod record;
mod subagents;
mod watchdog;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agent_client_protocol::v1::schema as acp;
use serde_json::{Map, Value, json};
use smol::channel::Sender;

use crate::acp_session::{
    self, Connection, Dialect, Established, Launch, Session, Setup, State, TurnEnd, describe,
    is_auth_required, prompt_status,
};
use crate::{
    AgentError, AgentEvent, Attachment, ItemContent, ItemStatus, LaunchEnv, ModelSpec,
    OptionDescriptor, OptionRole, ProviderKind, ResumeCursor, SessionHandle, SessionOptions,
    SessionProcesses, ThreadItem, TokenUsage,
};

/// The directories the Antigravity CLI launched with `launch_env` keeps its
/// configuration and conversation state in: `~/.gemini/antigravity-cli`.
pub fn state_dirs(launch_env: &LaunchEnv) -> Vec<PathBuf> {
    launch_env
        .child_home(ProviderKind::Antigravity)
        .map(|home| home.join(".gemini").join("antigravity-cli"))
        .into_iter()
        .collect()
}

/// The user-level MCP configuration file Antigravity CLI documents:
/// `~/.gemini/config/mcp_config.json`.
pub fn mcp_config_path(launch_env: &LaunchEnv) -> Option<PathBuf> {
    launch_env
        .child_home(ProviderKind::Antigravity)
        .map(|home| home.join(".gemini").join("config").join("mcp_config.json"))
}

/// Start (or resume) an Antigravity session.
pub async fn start(opts: SessionOptions) -> Result<SessionHandle, AgentError> {
    if opts.fork.is_some() {
        return Err(AgentError::Protocol(
            "session fork is not supported for Antigravity".into(),
        ));
    }
    acp_session::start(ProviderKind::Antigravity, Antigravity::default(), opts).await
}

/// The models Antigravity's `session/new` advertises for the signed-in account,
/// each with the model-scoped options (such as `thought_level`) reported when
/// selected via `session/set_config_option`.
pub async fn list_models(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
    processes: &SessionProcesses,
) -> Result<Vec<ModelSpec>, AgentError> {
    outside_a_thread(
        binary_path,
        launch_env,
        processes,
        async move |connection, init, cwd| {
            let new = create_session(connection, cwd)
                .await?
                .ok_or_else(signed_out)?;
            let models = list_session_models(connection, &new).await;
            close_session(connection, init, &new.session_id).await;
            Ok(models)
        },
    )
    .await
}

/// Whether the agent opens a session for the account it is launched with.
/// The agent answers at once either way and never starts a sign-in.
pub async fn signed_in(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
) -> Result<bool, AgentError> {
    outside_a_thread(
        binary_path,
        launch_env,
        &SessionProcesses::default(),
        async move |connection, init, cwd| Ok(open_session(connection, init, cwd).await?.is_some()),
    )
    .await
}

/// Sign the account out with the agent's own `logout`, which forgets the
/// sign-in for every `agy` that shares it.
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
                .send_request(acp::LogoutRequest::new())
                .block_task()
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

/// Run `ask` against an `agy acp` started for no thread, in a directory of
/// its own that is removed afterwards.
async fn outside_a_thread<R: Send + 'static>(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
    processes: &SessionProcesses,
    ask: impl AsyncFnOnce(&Connection, &acp::InitializeResponse, &Path) -> Result<R, AgentError>
    + Send
    + 'static,
) -> Result<R, AgentError> {
    let cwd = std::env::temp_dir().join(format!("tcode-agy-probe-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&cwd).map_err(|err| {
        AgentError::Spawn(format!(
            "could not make a directory to start Antigravity in: {err}"
        ))
    })?;
    let opts = SessionOptions {
        cwd: cwd.clone(),
        model: None,
        resume: None,
        fork: None,
        binary_path,
        option_selections: Vec::new(),
        mcp_servers: Vec::new(),
        launch_env,
        extra_args: Vec::new(),
        acp: None,
        instructions: None,
        processes: processes.clone(),
        clock: Default::default(),
        worktrees: Vec::new(),
        write_journal: None,
    };
    let session_cwd = cwd.clone();
    let answer = acp_session::query(
        ProviderKind::Antigravity,
        Antigravity::default(),
        opts,
        async move |connection, init| ask(connection, init, &session_cwd).await,
    )
    .await;
    if let Err(err) = crate::process::unblock(move || std::fs::remove_dir_all(&cwd)).await {
        log::warn!("could not remove Antigravity's probe directory: {err}");
    }
    answer
}

/// Open a session in `cwd`, leaving it open until [`close_session`]. `None`
/// when the agent asks for credentials it has none of.
async fn create_session(
    connection: &Connection,
    cwd: &Path,
) -> Result<Option<acp::NewSessionResponse>, AgentError> {
    let new_session = async || {
        connection
            .send_request(acp::NewSessionRequest::new(cwd.to_path_buf()))
            .block_task()
            .await
    };
    let mut new = new_session().await;
    if matches!(&new, Err(err) if is_auth_required(err)) && sign_in_with_api_key(connection).await {
        new = new_session().await;
    }
    match new {
        Ok(new) => Ok(Some(new)),
        Err(err) if is_auth_required(&err) => Ok(None),
        Err(err) => Err(AgentError::Protocol(format!(
            "Antigravity could not open a session: {}",
            describe(&err)
        ))),
    }
}

async fn close_session(
    connection: &Connection,
    init: &acp::InitializeResponse,
    session_id: &acp::SessionId,
) {
    if init.agent_capabilities.session_capabilities.close.is_some()
        && let Err(err) = connection
            .send_request(acp::CloseSessionRequest::new(session_id.clone()))
            .block_task()
            .await
    {
        log::debug!(
            "antigravity: session/close after a probe failed: {}",
            describe(&err)
        );
    }
}

/// Open a session in `cwd` and close it again, for what `session/new` says
/// of the account. `None` when the agent asks for credentials it has none of.
async fn open_session(
    connection: &Connection,
    init: &acp::InitializeResponse,
    cwd: &Path,
) -> Result<Option<acp::NewSessionResponse>, AgentError> {
    let Some(new) = create_session(connection, cwd).await? else {
        return Ok(None);
    };
    close_session(connection, init, &new.session_id).await;
    Ok(Some(new))
}

/// Read the model list from `new` and probe each non-default model via
/// `session/set_config_option` so its `ModelSpec::options` carries its own
/// model-scoped controls (such as `thought_level`).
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
            .send_request(acp::SetSessionConfigOptionRequest::new(
                new.session_id.clone(),
                config_id.clone(),
                acp::SessionConfigOptionValue::value_id(acp::SessionConfigValueId::new(
                    spec.id.as_str(),
                )),
            ))
            .block_task()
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

/// Model-scoped option descriptors from `config_options` (excluding the model
/// selector itself and thread-level permission controls).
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

/// Ask a short-lived `agy --print /usage --output-format json` process for
/// account quota windows (handled locally by the CLI with zero model turns).
///
/// Print mode signs in on its own when it finds no Google sign-in: it opens
/// Google's sign-in page in the browser and waits a minute for it (1.5.15,
/// also when `GEMINI_API_KEY` is set, before or after `agy acp` has chosen the
/// key). So it is started only for a Google sign-in, which `session/new`
/// reports at once without signing in, and never while the key is set.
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
    if !signed_in(binary_path.clone(), launch_env.clone()).await? {
        return Err(signed_out());
    }
    let binary = crate::resolve_binary(binary_path.as_deref(), "agy")?;
    let binary_display = binary.to_string_lossy().into_owned();
    let mut cmd = crate::process::command(&binary);
    cmd.arg("--print")
        .arg("/usage")
        .arg("--output-format")
        .arg("json")
        .current_dir(std::env::temp_dir());
    for (key, value) in launch_env.pairs(ProviderKind::Antigravity) {
        cmd.env(key, value);
    }
    let output = crate::process::tree_output(cmd)
        .await
        .map_err(|err| AgentError::Spawn(format!("spawning `{binary_display}`: {err}")))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    // A failed command still prints its envelope, whose `error` says why.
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

/// Answer the agent's "Authentication required" with its API-key sign-in,
/// which reads `GEMINI_API_KEY` from the agent's own environment and is
/// refused when there is none. `agy acp` asks for credentials until a client
/// has chosen a sign-in method once, and keeps the choice afterwards (1.5.14:
/// with the key set and no Google login, `session/new` is refused before this
/// request and answered after it, in that process and the next).
async fn sign_in_with_api_key(connection: &Connection) -> bool {
    connection
        .send_request(acp::AuthenticateRequest::new("gemini-api-key"))
        .block_task()
        .await
        .is_ok()
}

fn signed_out() -> AgentError {
    AgentError::Provider(
        "Antigravity is not signed in. Sign in, or set GEMINI_API_KEY, in Settings → Harnesses → Antigravity, then try again."
            .into(),
    )
}

/// Build `agy acp` launch arguments: `--process-per-session` is passed when
/// HTTP MCP servers are attached (as Antigravity's ACP docs specify), and
/// `--dangerously-skip-permissions` when Full access is selected, unless
/// already supplied in `extra_args`.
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

/// Build the `_meta` object for `session/new` and `session/resume` carrying
/// `_meta.antigravity.systemPrompt.append` when the server advertises it.
pub(crate) fn session_meta(
    init: &acp::InitializeResponse,
    instructions: Option<&str>,
) -> Option<acp::Meta> {
    let instructions = instructions.filter(|text| !text.trim().is_empty())?;
    let supports_append = init
        .agent_capabilities
        .meta
        .as_ref()
        .and_then(|meta| meta.get("antigravity"))
        .and_then(|ag| ag.get("systemPrompt"))
        .and_then(|sp| sp.get("append"))
        .and_then(Value::as_bool)
        == Some(true);
    if !supports_append {
        return None;
    }
    let mut meta = Map::new();
    meta.insert(
        "antigravity".to_string(),
        json!({ "systemPrompt": { "append": instructions } }),
    );
    Some(meta)
}

/// Antigravity names an MCP tool `mcp_<server>_<tool>` (and reports it in ACP
/// tool titles as `Run mcp_<server>_<tool>`), which cannot be split back on
/// `_` because server names themselves contain underscores. Against the
/// session's known server names, normalize it to `server/tool` so
/// [`crate::ToolName`] and Tcode's own tool views recognize it.
pub(super) fn normalize_mcp_tool_name(raw: &str, mcp_servers: &[String]) -> Option<String> {
    let stripped = raw.strip_prefix("Run ").unwrap_or(raw);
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
    /// The agent's own record of the session (`conversations/<id>.db`).
    record: Mutex<Option<SessionRecord>>,
    /// Incremental tailer of the session's `transcript.jsonl` to surface
    /// mid-session served-model switches (e.g. Orchestrator planner <-> worker).
    model_tailer: Mutex<Option<record::ParentModelTailer>>,
    /// Tracks the last seen step index and any open autonomous (proactive)
    /// turn so both `session_update` and the background watcher stay in sync.
    proactive: Arc<Mutex<subagents::ProactiveTracker>>,
    /// `invoke_subagent` calls observed on the ACP wire, keyed by `toolCallId`,
    /// so their immediate spawn-ack `completed` updates do not prematurely
    /// close the subagent item.
    spawned_subagents: Mutex<HashMap<String, subagents::SpawnedSubagent>>,
    /// In-flight `exit_plan_mode` / `enter_plan_mode` calls observed on the ACP
    /// wire, keyed by `toolCallId`, so their `tool_call_update` frames stay on
    /// `ItemContent::Plan` / `ItemContent::PlanModeEntered`.
    plan_mode_calls: Mutex<HashMap<String, PlanModeCall>>,
    /// Control channel for the session's background subagent/proactive watcher.
    watcher: Mutex<Option<Sender<subagents::WatcherCommand>>>,
    /// When the agent was last heard from in the open turn ([`watchdog`]),
    /// on the host's clock the session started with.
    watchdog: Arc<watchdog::Watchdog>,
    clock: Mutex<Option<crate::Clock>>,
    /// MCP server names registered for this session (Tcode's in-process
    /// servers plus user-configured servers in `mcp_config.json`), used to
    /// normalize `Run mcp_<server>_<tool>` titles back to `server/tool`.
    mcp_servers: Arc<Mutex<Vec<String>>>,
}

#[derive(Clone)]
struct SessionRecord {
    path: PathBuf,
}

#[derive(Clone)]
enum PlanModeCall {
    Exit { plan: String },
    Enter { reason: Option<String> },
}

impl PlanModeCall {
    fn from_tool_call(call: &acp::ToolCall) -> Option<Self> {
        match call.title.as_str() {
            "Run exit_plan_mode" => {
                let plan = plan_input(call.raw_input.as_ref())?;
                Some(Self::Exit { plan })
            }
            "Run enter_plan_mode" => Some(Self::Enter {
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
        }
    }
}

fn plan_input(raw_input: Option<&Value>) -> Option<String> {
    raw_input?
        .get("plan")
        .and_then(Value::as_str)
        .filter(|plan| !plan.trim().is_empty())
        .map(str::to_owned)
}

fn reason_input(raw_input: Option<&Value>) -> Option<String> {
    raw_input?
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .map(str::to_owned)
}

impl Antigravity {
    fn send_watcher(&self, command: subagents::WatcherCommand) {
        if let Some(tx) = self
            .watcher
            .lock()
            .unwrap_or_else(|held| held.into_inner())
            .as_ref()
        {
            let _ = tx.try_send(command);
        }
    }

    fn session_record(&self) -> Option<SessionRecord> {
        self.record
            .lock()
            .unwrap_or_else(|held| held.into_inner())
            .clone()
    }

    fn poll_served_models(&self) -> Vec<AgentEvent> {
        let mut guard = self
            .model_tailer
            .lock()
            .unwrap_or_else(|held| held.into_inner());
        guard.as_mut().map_or_else(Vec::new, |t| t.poll())
    }

    /// Whether `update` begins autonomous (proactive) work when no turn is
    /// open. Late `tool_call_update`s for a tool from an earlier turn (such as
    /// a `schedule` timer completing) stay on that tool and do not open a new
    /// turn.
    fn starts_proactive_turn(&self, state: &State, update: &acp::SessionUpdate) -> bool {
        if state.turn().is_some() {
            return false;
        }
        match update {
            acp::SessionUpdate::AgentMessageChunk(chunk)
            | acp::SessionUpdate::AgentThoughtChunk(chunk) => !chunk_is_empty(&chunk.content),
            acp::SessionUpdate::ToolCall(call) => {
                !state.has_tool(&call.tool_call_id.0)
                    && !self
                        .spawned_subagents
                        .lock()
                        .unwrap_or_else(|held| held.into_inner())
                        .contains_key(call.tool_call_id.0.as_ref())
                    && !self
                        .plan_mode_calls
                        .lock()
                        .unwrap_or_else(|held| held.into_inner())
                        .contains_key(call.tool_call_id.0.as_ref())
            }
            acp::SessionUpdate::ToolCallUpdate(update) => {
                !state.has_tool(&update.tool_call_id.0)
                    && !self
                        .spawned_subagents
                        .lock()
                        .unwrap_or_else(|held| held.into_inner())
                        .contains_key(update.tool_call_id.0.as_ref())
                    && !self
                        .plan_mode_calls
                        .lock()
                        .unwrap_or_else(|held| held.into_inner())
                        .contains_key(update.tool_call_id.0.as_ref())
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

/// When Antigravity's `read_file` reads an image over ACP (`agy` 1.5.x), it
/// sends only the text placeholder `"Showing binary file of type image/..."`
/// with no `ContentBlock::Image`. Extract the file path and declared MIME type
/// so Tcode can capture the image bytes from disk.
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
    use base64::Engine as _;
    match std::fs::read(path) {
        Ok(bytes) => {
            let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
            crate::tool_output::image(declared_mime, &encoded)
        }
        Err(error) => {
            log::warn!(
                "antigravity: could not preserve image read {}: {error}",
                path.display()
            );
            None
        }
    }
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
        // `agy acp` omits `mcpCapabilities.http` from `initialize` yet connects
        // to HTTP `mcpServers` passed in `session/new` and `session/resume`.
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
        *self
            .mcp_servers
            .lock()
            .unwrap_or_else(|held| held.into_inner()) = known_servers;
        let meta = session_meta(setup.init, opts.instructions.as_deref());
        if meta.is_none()
            && opts
                .instructions
                .as_deref()
                .is_some_and(|text| !text.trim().is_empty())
        {
            // The session carries Tcode's instructions nowhere else, and the
            // thread's status lists them as given.
            setup
                .warn(
                    "This Antigravity version takes no appended session instructions, so Tcode's instructions for its tools were not given to the model"
                        .into(),
                )
                .await;
        }
        let resumed_id = opts
            .resume
            .as_ref()
            .and_then(|cursor| cursor.0.get("session_id"))
            .and_then(Value::as_str)
            .map(str::to_string);

        let mut established_session = None;
        let mut anew = false;
        let resumed = resumed_id.is_some();
        if let Some(session_id) = resumed_id {
            let session_id = acp::SessionId::new(session_id);
            let mut reattached = setup
                .reattach(&session_id, &mcp_servers, meta.as_ref())
                .await;
            if matches!(&reattached, Some(Err(err)) if is_auth_required(err))
                && sign_in_with_api_key(setup.connection).await
            {
                reattached = setup
                    .reattach(&session_id, &mcp_servers, meta.as_ref())
                    .await;
            }
            match reattached {
                Some(Ok((modes, config_options))) => {
                    established_session = Some((session_id, modes, config_options));
                }
                Some(Err(err)) => {
                    log::warn!(
                        "antigravity: the session could not be resumed ({}); starting a fresh session",
                        describe(&err)
                    );
                    setup
                        .warn(
                            "Antigravity could not resume the previous conversation; starting a new one"
                                .into(),
                        )
                        .await;
                    anew = true;
                }
                None => {}
            }
        }

        let (session_id, modes, config_options) = match established_session {
            Some(session) => session,
            None => {
                let new_session = async || {
                    let mut request = acp::NewSessionRequest::new(opts.cwd.clone())
                        .mcp_servers(mcp_servers.clone());
                    if let Some(meta) = &meta {
                        request = request.meta(meta.clone());
                    }
                    setup.connection.send_request(request).block_task().await
                };
                let mut new = new_session().await;
                if matches!(&new, Err(err) if is_auth_required(err))
                    && sign_in_with_api_key(setup.connection).await
                {
                    new = new_session().await;
                }
                let new = new.map_err(|err| {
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

        setup.adopt(modes.as_ref(), config_options.as_deref());
        let mut config_options = config_options.unwrap_or_default();
        if let Some(model) = &opts.model
            && let Some(selected) = setup
                .select_model(&session_id, model, &config_options)
                .await
        {
            config_options = selected;
        }
        setup
            .restore_options(&session_id, modes.as_ref(), &config_options)
            .await;

        if let Some(state_dir) = state_dirs(&opts.launch_env).into_iter().next() {
            let path = record::path(&state_dir, &session_id.0);
            let transcript = record::transcript_path(&state_dir, &session_id.0);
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
            // A session that goes on has steps already; a new one has none.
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
            *self.record.lock().unwrap_or_else(|held| held.into_inner()) =
                Some(SessionRecord { path });
            *self
                .model_tailer
                .lock()
                .unwrap_or_else(|held| held.into_inner()) = Some(model_tailer);
            self.proactive
                .lock()
                .unwrap_or_else(|held| held.into_inner())
                .seen = seen;

            let (tx, rx) = smol::channel::unbounded();
            *self.watcher.lock().unwrap_or_else(|held| held.into_inner()) = Some(tx);
            let watcher = subagents::run_watcher(subagents::WatcherContext {
                state_dir,
                session_id: session_id.0.to_string(),
                parent_cwd: opts.cwd.clone(),
                acp_state: setup.state.clone(),
                proactive: self.proactive.clone(),
                mcp_servers: self.mcp_servers.clone(),
                events: setup.events.clone(),
                controls: rx,
                clock: opts.clock.clone(),
            });
            // On the session's connection, the thread its notifications are
            // handled on ([`subagents::run_watcher`]).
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

        *self.clock.lock().unwrap_or_else(|held| held.into_inner()) = Some(opts.clock.clone());
        let watchdog = watchdog::run(
            self.watchdog.clone(),
            setup.state.clone(),
            self.proactive.clone(),
            setup.events.clone(),
            opts.processes.clone(),
            opts.clock.clone(),
        );
        // On the session's connection, as the watcher is.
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
        if let Some(clock) = self
            .clock
            .lock()
            .unwrap_or_else(|held| held.into_inner())
            .as_ref()
        {
            self.watchdog.hear(clock.now());
        }

        let mut events = Vec::new();
        if self.starts_proactive_turn(state, &notification.update) {
            let turn_id = format!("proactive-{}", uuid::Uuid::new_v4());
            let mut tracker = self
                .proactive
                .lock()
                .unwrap_or_else(|held| held.into_inner());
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
                        events.push(AgentEvent::ItemCompleted(ThreadItem {
                            id: spawn.tool_call_id,
                            parent_item_id: None,
                            content: ItemContent::Subagent {
                                agent_type: spawn.agent_type,
                                description: spawn.description,
                                status: ItemStatus::Failed,
                                summary,
                                model: spawn.model,
                                effort: None,
                            },
                        }));
                    } else {
                        events.extend(subagents::spawn_events(&spawn));
                        let tool_call_id = spawn.tool_call_id.clone();
                        self.spawned_subagents
                            .lock()
                            .unwrap_or_else(|held| held.into_inner())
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
                if let Some(active) = self
                    .proactive
                    .lock()
                    .unwrap_or_else(|held| held.into_inner())
                    .active
                    .as_mut()
                {
                    active.usage_seen = false;
                }
                if call.status != acp::ToolCallStatus::Failed
                    && let Some(plan_call) = PlanModeCall::from_tool_call(call)
                {
                    events.extend(state.flush_text());
                    let id = call.tool_call_id.0.to_string();
                    let item = ThreadItem {
                        id: id.clone(),
                        parent_item_id: None,
                        content: plan_call.item_content(),
                    };
                    if call.status == acp::ToolCallStatus::Completed {
                        events.push(AgentEvent::ItemCompleted(item));
                    } else {
                        self.plan_mode_calls
                            .lock()
                            .unwrap_or_else(|held| held.into_inner())
                            .insert(id, plan_call);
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
                let spawn = self
                    .spawned_subagents
                    .lock()
                    .unwrap_or_else(|held| held.into_inner())
                    .get(id)
                    .cloned();
                if let Some(spawn) = spawn {
                    if update.fields.status == Some(acp::ToolCallStatus::Failed) {
                        self.spawned_subagents
                            .lock()
                            .unwrap_or_else(|held| held.into_inner())
                            .remove(id);
                        self.send_watcher(subagents::WatcherCommand::SpawnFailed(id.to_owned()));
                        let summary = tool_error_summary(
                            update.fields.content.as_deref(),
                            update.fields.raw_output.as_ref(),
                        );
                        events.push(AgentEvent::ItemCompleted(ThreadItem {
                            id: spawn.tool_call_id,
                            parent_item_id: None,
                            content: ItemContent::Subagent {
                                agent_type: spawn.agent_type,
                                description: spawn.description,
                                status: ItemStatus::Failed,
                                summary,
                                model: spawn.model,
                                effort: None,
                            },
                        }));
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
                    // The immediate `completed` update on `invoke_subagent`
                    // only acknowledges the async spawn; the watcher settles
                    // the subagent item from its on-disk trajectory.
                    return events;
                }
                let plan_update = {
                    let mut calls = self
                        .plan_mode_calls
                        .lock()
                        .unwrap_or_else(|held| held.into_inner());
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
                    match update.fields.status {
                        Some(acp::ToolCallStatus::Failed) => {
                            let summary = tool_error_summary(
                                update.fields.content.as_deref(),
                                update.fields.raw_output.as_ref(),
                            );
                            events.push(AgentEvent::ItemCompleted(ThreadItem {
                                id: item_id,
                                parent_item_id: None,
                                content: plan_call.failed_tool_call(summary),
                            }));
                        }
                        Some(acp::ToolCallStatus::Completed) => {
                            events.push(AgentEvent::ItemCompleted(ThreadItem {
                                id: item_id,
                                parent_item_id: None,
                                content: plan_call.item_content(),
                            }));
                        }
                        _ => {
                            events.push(AgentEvent::ItemUpdated(ThreadItem {
                                id: item_id,
                                parent_item_id: None,
                                content: plan_call.item_content(),
                            }));
                        }
                    }
                    return events;
                }
                if state.tool_title(id) == Some("Run manage_subagents") {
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
            let mut tracker = self
                .proactive
                .lock()
                .unwrap_or_else(|held| held.into_inner());
            events.extend(tracker.settle_backgrounded_tool(&tool_id));
        }

        if is_usage_update {
            let served = self.poll_served_models();
            if !served.is_empty() {
                events.extend(state.flush_text());
                events.extend(served);
            }
            let mut tracker = self
                .proactive
                .lock()
                .unwrap_or_else(|held| held.into_inner());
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
        _raw_input: Option<&Value>,
    ) -> Option<String> {
        let servers = self
            .mcp_servers
            .lock()
            .unwrap_or_else(|held| held.into_inner());
        normalize_mcp_tool_name(title, &servers)
    }

    fn turn_end(
        &self,
        state: &mut State,
        result: Result<acp::PromptResponse, agent_client_protocol::Error>,
    ) -> TurnEnd {
        let (mut status, message) = prompt_status(&result);
        let rec = self.session_record();
        let last = rec.as_ref().and_then(|rec| record::last_step(&rec.path));
        {
            let mut tracker = self
                .proactive
                .lock()
                .unwrap_or_else(|held| held.into_inner());
            tracker.active = None;
            if let Some(last) = last {
                // The error itself is the message the agent sent with the turn.
                if status == crate::TurnStatus::Completed
                    && last.error
                    && tracker.seen.is_some_and(|seen| last.index > seen)
                {
                    status = crate::TurnStatus::Failed;
                }
                tracker.seen = Some(last.index);
            }
        }
        let context = state.usage();
        let usage = result
            .ok()
            .and_then(|response| response.usage)
            .map(|usage| TokenUsage {
                freshness: crate::ContextFreshness::Current,
                turn_processed_tokens: Some(usage.total_tokens),
                input_tokens: Some(usage.input_tokens),
                cached_input_tokens: usage.cached_read_tokens,
                output_tokens: Some(usage.output_tokens),
                used_tokens: context.and_then(|context| context.used_tokens),
                context_window: context.and_then(|context| context.context_window),
                cost_usd: context.and_then(|context| context.cost_usd),
                ..TokenUsage::default()
            })
            .or(context);
        TurnEnd {
            status,
            message,
            usage,
        }
    }

    fn before_turn_complete(
        &self,
        state: &State,
        turn_id: &str,
        status: crate::TurnStatus,
    ) -> Vec<AgentEvent> {
        self.proactive
            .lock()
            .unwrap_or_else(|held| held.into_inner())
            .background_open_tools(state, turn_id, status)
    }

    fn on_interrupt(&self, state: &mut State) -> Vec<AgentEvent> {
        let active_turn_id = {
            let mut tracker = self
                .proactive
                .lock()
                .unwrap_or_else(|held| held.into_inner());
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
        // `agy acp` steers a running turn when a second `session/prompt` arrives
        // on the same session: it immediately answers the superseded prompt with
        // `end_turn` and keeps streaming until the steering prompt completes.
        if session.steer_prompt(session_id, &text, &attachments) {
            self.proactive
                .lock()
                .unwrap_or_else(|held| held.into_inner())
                .active = None;
            session.emit(AgentEvent::SteerAccepted { request_id }).await;
        } else {
            session.emit(AgentEvent::SteerRejected { request_id }).await;
        }
    }

    fn owned_config_options(&self) -> &'static [&'static str] {
        &[acp_session::MODEL_OPTION_ID]
    }

    fn on_close(&self) {
        if let Some(tx) = self
            .watcher
            .lock()
            .unwrap_or_else(|held| held.into_inner())
            .take()
        {
            let _ = tx.try_send(subagents::WatcherCommand::Close);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notification(update: Value) -> acp::SessionNotification {
        serde_json::from_value(json!({
            "sessionId": "session-1",
            "update": update,
        }))
        .unwrap()
    }

    #[test]
    fn launch_args_pass_process_per_session_and_full_access_without_duplicates() {
        assert_eq!(launch_args(false, false, &[]), vec!["acp"]);
        assert_eq!(
            launch_args(true, false, &[]),
            vec!["acp", "--process-per-session"]
        );
        assert_eq!(
            launch_args(false, true, &[]),
            vec!["acp", "--dangerously-skip-permissions"]
        );
        assert_eq!(
            launch_args(true, true, &["--sandbox".into()]),
            vec![
                "acp",
                "--process-per-session",
                "--dangerously-skip-permissions",
                "--sandbox"
            ]
        );
        assert_eq!(
            launch_args(
                true,
                true,
                &[
                    "--process-per-session".into(),
                    "--dangerously-skip-permissions".into(),
                    "--sandbox".into()
                ]
            ),
            vec![
                "acp",
                "--process-per-session",
                "--dangerously-skip-permissions",
                "--sandbox"
            ]
        );
    }

    /// `_meta.antigravity.systemPrompt.append` is sent only when `initialize`
    /// advertises it (observed in `agy acp` 1.5.13).
    #[test]
    fn session_meta_carries_system_prompt_append_only_when_advertised() {
        let advertised: acp::InitializeResponse = serde_json::from_value(json!({
            "protocolVersion": 1,
            "agentCapabilities": {
                "_meta": {
                    "antigravity": {
                        "tier": true,
                        "systemPrompt": { "append": true }
                    }
                }
            }
        }))
        .unwrap();
        let unadvertised: acp::InitializeResponse = serde_json::from_value(json!({
            "protocolVersion": 1,
            "agentCapabilities": {}
        }))
        .unwrap();

        let meta = session_meta(&advertised, Some("Use project conventions.")).unwrap();
        assert_eq!(
            meta.get("antigravity"),
            Some(&json!({ "systemPrompt": { "append": "Use project conventions." } }))
        );
        assert!(session_meta(&advertised, Some("   ")).is_none());
        assert!(session_meta(&unadvertised, Some("Use project conventions.")).is_none());
    }

    /// `session/prompt.usage.totalTokens` is per-turn, not cumulative: leaving
    /// `total_processed_tokens` empty lets `Timeline` accumulate across turns.
    /// Interrupted and failed turns also advance `seen` so the next turn does
    /// not inherit an earlier step window.
    #[test]
    fn turn_end_reports_per_turn_processed_tokens_and_advances_seen() {
        let dir = std::env::temp_dir().join(format!("tcode-agy-turn-end-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("session.db");
        smol::future::block_on(async {
            let database = turso::Builder::new_local(&db.to_string_lossy())
                .build()
                .await
                .unwrap();
            let connection = database.connect().unwrap();
            connection
                .execute(
                    "CREATE TABLE steps (idx integer, step_type integer NOT NULL DEFAULT 0, status integer NOT NULL DEFAULT 3, PRIMARY KEY (idx))",
                    (),
                )
                .await
                .unwrap();
            for (idx, kind) in [(0_i64, 14_i64), (1, 15)] {
                connection
                    .execute(
                        "INSERT INTO steps (idx, step_type) VALUES (?, ?)",
                        (idx, kind),
                    )
                    .await
                    .unwrap();
            }
        });

        let dialect = Antigravity::default();
        *dialect.record.lock().unwrap() = Some(SessionRecord { path: db.clone() });
        let mut state = State::new(ProviderKind::Antigravity, PathBuf::from("/repo"));
        let response: acp::PromptResponse = serde_json::from_value(json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 2236,
                "cachedReadTokens": 12568,
                "outputTokens": 32,
                "totalTokens": 14836
            }
        }))
        .unwrap();

        let end = dialect.turn_end(&mut state, Ok(response));
        let usage = end.usage.expect("turn usage");
        assert_eq!(usage.turn_processed_tokens, Some(14836));
        assert_eq!(usage.total_processed_tokens, None);
        assert_eq!(dialect.proactive.lock().unwrap().seen, Some(1));

        // Even an interrupted turn advances `seen` so a later proactive turn
        // will not recount steps before it.
        smol::future::block_on(async {
            let database = turso::Builder::new_local(&db.to_string_lossy())
                .build()
                .await
                .unwrap();
            let connection = database.connect().unwrap();
            connection
                .execute(
                    "INSERT INTO steps (idx, step_type) VALUES (?, ?)",
                    (2_i64, 15_i64),
                )
                .await
                .unwrap();
        });
        let cancelled: acp::PromptResponse = serde_json::from_value(json!({
            "stopReason": "cancelled"
        }))
        .unwrap();
        let end = dialect.turn_end(&mut state, Ok(cancelled));
        assert_eq!(end.status, crate::TurnStatus::Interrupted);
        assert_eq!(dialect.proactive.lock().unwrap().seen, Some(2));

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn launch_option_override_matches_full_access_flag() {
        let dialect = Antigravity::default();
        let plain = Launch {
            program: PathBuf::from("agy"),
            args: vec!["acp".into()],
            env: Vec::new(),
            client_meta: None,
        };
        assert_eq!(dialect.launch_option_override(&plain), None);

        let full = Launch {
            program: PathBuf::from("agy"),
            args: vec!["acp".into(), "--dangerously-skip-permissions".into()],
            env: Vec::new(),
            client_meta: None,
        };
        assert_eq!(
            dialect.launch_option_override(&full),
            Some(("mode".into(), json!(crate::ANTIGRAVITY_FULL_ACCESS_MODE)))
        );
    }

    /// Autonomous updates after a prompt returns open a proactive turn and can
    /// be interrupted on Stop, while late `tool_call_update`s on an earlier
    /// turn's `schedule` tool do not open a turn of their own.
    #[test]
    fn proactive_reply_opens_and_interrupts_cleanly() {
        let dialect = Antigravity::default();
        dialect.proactive.lock().unwrap().seen = Some(3);

        let mut state = State::new(ProviderKind::Antigravity, PathBuf::from("/repo"));
        // Seed a `schedule` tool from turn 1 that stayed in_progress.
        let _ = state.begin_agent_turn("turn-1");
        let _ = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call_sched",
                "title": "Run schedule",
                "kind": "other",
                "status": "in_progress"
            })),
        );
        // Stopping a sent turn does not end it prematurely in `on_interrupt`.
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

        // Late `schedule` completion does not open a proactive turn.
        let sched_done = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "call_sched",
                "status": "completed"
            })),
        );
        assert!(matches!(
            sched_done.as_slice(),
            [AgentEvent::ItemCompleted(_)]
        ));
        assert_eq!(state.turn(), None);

        // Autonomous reply text opens a proactive turn.
        let opened = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Timer fired!" }
            })),
        );
        assert!(matches!(
            opened.as_slice(),
            [AgentEvent::TurnStarted { .. }, AgentEvent::Delta { .. }]
        ));
        assert!(state.turn().is_some());

        // `usage_update` arms the watcher check without resetting on prose chunks.
        let _ = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "usage_update",
                "used": 162,
                "size": 1048576
            })),
        );
        assert!(
            dialect
                .proactive
                .lock()
                .unwrap()
                .active
                .as_ref()
                .is_some_and(|active| active.usage_seen)
        );

        // Interrupting an open proactive turn closes it cleanly as Interrupted.
        let interrupted = dialect.on_interrupt(&mut state);
        assert!(interrupted.iter().any(|event| matches!(
            event,
            AgentEvent::TurnCompleted {
                status: crate::TurnStatus::Interrupted,
                ..
            }
        )));
        assert_eq!(state.turn(), None);
        assert!(dialect.proactive.lock().unwrap().active.is_none());
    }

    /// `invoke_subagent` emits a `Subagent` item in progress and ignores the
    /// immediate `completed` spawn-ack `tool_call_update`.
    #[test]
    fn invoke_subagent_maps_to_subagent_item_and_suppresses_spawn_ack() {
        let dialect = Antigravity::default();
        let mut state = State::new(ProviderKind::Antigravity, PathBuf::from("/repo"));
        let _ = state.begin_agent_turn("turn-1");

        let started = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call_sub",
                "title": "Run invoke_subagent",
                "kind": "other",
                "status": "in_progress",
                "rawInput": {
                    "TypeName": "research",
                    "Role": "Explorer",
                    "Prompt": "Check README.md"
                }
            })),
        );
        assert!(matches!(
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
            ] if id == "call_sub" && agent_type == "research" && description == "Explorer"
                && parent == "call_sub" && text == "Check README.md"
        ));

        let ack = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "call_sub",
                "status": "completed"
            })),
        );
        assert!(ack.is_empty());
    }

    /// `model_options` extracts model-scoped controls (`thought_level` ->
    /// `EFFORT_OPTION_ID`) and drops the model selector and permission mode
    /// (observed in `agy acp` 1.5.20).
    #[test]
    fn model_options_extracts_thought_level_and_excludes_model_and_permission_mode() {
        let with_effort: Vec<acp::SessionConfigOption> = serde_json::from_value(json!([
            {
                "id": "model",
                "name": "Model",
                "category": "model",
                "type": "select",
                "currentValue": "model-a",
                "options": [
                    { "value": "model-a", "name": "Model A" },
                    { "value": "model-b", "name": "Model B" }
                ]
            },
            {
                "id": "thought_level",
                "name": "Thinking Level",
                "category": "thought_level",
                "type": "select",
                "currentValue": "high",
                "options": [
                    { "value": "low", "name": "Low" },
                    { "value": "high", "name": "High" },
                    { "value": "xhigh", "name": "Extra" }
                ]
            },
            {
                "id": "mode",
                "name": "Mode",
                "category": "mode",
                "type": "select",
                "currentValue": "default",
                "options": [
                    { "value": "default", "name": "Default" }
                ]
            }
        ]))
        .unwrap();

        let extracted = model_options(&with_effort);
        assert_eq!(extracted.len(), 1);
        match &extracted[0] {
            OptionDescriptor::Select {
                id,
                label,
                options,
                default_value,
                role,
                ..
            } => {
                assert_eq!(id, crate::EFFORT_OPTION_ID);
                assert_eq!(label, "Thinking Level");
                assert_eq!(*role, OptionRole::Effort);
                assert_eq!(default_value.as_deref(), Some("high"));
                let values: Vec<_> = options.iter().map(|opt| opt.value.as_str()).collect();
                assert_eq!(values, ["low", "high", "xhigh"]);
            }
            other => panic!("expected effort select descriptor, got {other:?}"),
        }

        let without_effort: Vec<acp::SessionConfigOption> = serde_json::from_value(json!([
            {
                "id": "model",
                "name": "Model",
                "category": "model",
                "type": "select",
                "currentValue": "model-b",
                "options": [
                    { "value": "model-b", "name": "Model B" }
                ]
            },
            {
                "id": "mode",
                "name": "Mode",
                "category": "mode",
                "type": "select",
                "currentValue": "default",
                "options": [
                    { "value": "default", "name": "Default" }
                ]
            }
        ]))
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
        let dialect = Antigravity::default();
        let mut state = State::new(ProviderKind::Antigravity, PathBuf::from("/repo"));
        let _ = state.begin_agent_turn("turn-1");

        let _ = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call_daemon",
                "title": "sleep 60",
                "kind": "execute",
                "status": "in_progress",
                "rawInput": { "CommandLine": "sleep 60", "IsDaemon": true }
            })),
        );
        let _ = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call_ask",
                "title": "Run ask_question",
                "kind": "other",
                "status": "in_progress"
            })),
        );
        assert!(
            dialect
                .before_turn_complete(&state, "turn-1", crate::TurnStatus::Interrupted)
                .is_empty()
        );

        let before = dialect.before_turn_complete(&state, "turn-1", crate::TurnStatus::Completed);
        assert!(matches!(
            before.as_slice(),
            [
                AgentEvent::ItemBackgrounded {
                    item_id,
                    parent_item_id: None
                },
                AgentEvent::BackgroundTasksChanged { count: 1 }
            ] if item_id == "call_daemon"
        ));
        let _ = state.end_turn(
            "turn-1",
            TurnEnd {
                status: crate::TurnStatus::Completed,
                message: None,
                usage: None,
            },
        );

        let settled = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "call_daemon",
                "status": "completed"
            })),
        );
        assert!(matches!(
            settled.as_slice(),
            [
                AgentEvent::ItemCompleted(_),
                AgentEvent::BackgroundTasksChanged { count: 0 }
            ]
        ));
    }

    /// Antigravity reports MCP calls in `title` as `Run mcp_<server>_<tool>`
    /// (and in child transcripts as `mcp_<server>_<tool>`). Normalizing against
    /// the session's server names turns them into `server/tool` so `ToolName`
    /// and Tcode's own tool views (such as `tcode_visualize`) recognize them,
    /// while leaving built-in tools untouched.
    #[test]
    fn mcp_tool_titles_normalize_to_slashed_server_and_tool_names() {
        let dialect = Antigravity::default();
        *dialect.mcp_servers.lock().unwrap() = vec![
            "tcode_visualize".into(),
            "tcode_control".into(),
            "tcode_pull_requests".into(),
            "my-docs".into(),
        ];

        let mut state = State::new(ProviderKind::Antigravity, PathBuf::from("/repo"));
        let _ = state.begin_agent_turn("turn-1");

        let started = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call_vis",
                "title": "Run mcp_tcode_visualize_visualize",
                "kind": "other",
                "status": "in_progress",
                "rawInput": { "title": "Overview", "html": "<div>ok</div>" }
            })),
        );
        assert!(matches!(
            started.as_slice(),
            [AgentEvent::ItemStarted(ThreadItem {
                content: ItemContent::ToolCall { name, .. },
                ..
            })] if name == "tcode_visualize/visualize"
        ));

        let completed = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "call_vis",
                "status": "completed",
                "rawOutput": "{\"rendered\":true}"
            })),
        );
        assert!(matches!(
            completed.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem {
                content: ItemContent::ToolCall { name, .. },
                ..
            })] if name == "tcode_visualize/visualize"
                && crate::ToolName::parse(name) == crate::ToolName {
                    server: Some("tcode_visualize"),
                    tool: "visualize",
                }
        ));

        let servers = dialect.mcp_servers.lock().unwrap().clone();
        assert_eq!(
            normalize_mcp_tool_name("Run mcp_tcode_pull_requests_link_pull_request", &servers)
                .as_deref(),
            Some("tcode_pull_requests/link_pull_request")
        );
        assert_eq!(
            normalize_mcp_tool_name("mcp_tcode_control_outline", &servers).as_deref(),
            Some("tcode_control/outline")
        );
        assert_eq!(
            normalize_mcp_tool_name("Run mcp_my_docs_search_pages", &servers).as_deref(),
            Some("my-docs/search_pages")
        );
        assert_eq!(normalize_mcp_tool_name("Run schedule", &servers), None);
        assert_eq!(normalize_mcp_tool_name("read_file", &servers), None);
    }

    /// `exit_plan_mode` and `enter_plan_mode` map to canonical `Plan` and
    /// `PlanModeEntered` items across `tool_call` -> `tool_call_update`
    /// (observed in `agy acp` 1.5.20 orchestrator turns), while failures keep
    /// their error visible as a failed `ToolCall` and empty plans fall through.
    #[test]
    fn plan_mode_tools_map_to_plan_and_plan_mode_entered() {
        let dialect = Antigravity::default();
        let mut state = State::new(ProviderKind::Antigravity, PathBuf::from("/repo"));
        let _ = state.begin_agent_turn("turn-1");

        let plan = "# Batch 1\n\n1. Update parser\n2. Run tests";
        let started_exit = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call_exit",
                "title": "Run exit_plan_mode",
                "kind": "other",
                "status": "in_progress",
                "rawInput": { "plan": plan }
            })),
        );
        assert!(matches!(
            started_exit.as_slice(),
            [AgentEvent::ItemStarted(ThreadItem {
                id,
                parent_item_id: None,
                content: ItemContent::Plan { markdown },
            })] if id == "call_exit" && markdown == plan
        ));

        let completed_exit = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "call_exit",
                "status": "completed",
                "rawOutput": "Plan mode is off."
            })),
        );
        assert!(matches!(
            completed_exit.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem {
                id,
                parent_item_id: None,
                content: ItemContent::Plan { markdown },
            })] if id == "call_exit" && markdown == plan
        ));

        let reason = "Tests failed twice.\n1. Foo failed\n2. Bar panicked";
        let started_enter = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call_enter",
                "title": "Run enter_plan_mode",
                "kind": "other",
                "status": "in_progress",
                "rawInput": { "reason": reason }
            })),
        );
        assert!(matches!(
            started_enter.as_slice(),
            [AgentEvent::ItemStarted(ThreadItem {
                id,
                parent_item_id: None,
                content: ItemContent::PlanModeEntered { reason: Some(text) },
            })] if id == "call_enter" && text == reason
        ));

        let completed_enter = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "call_enter",
                "status": "completed",
                "rawOutput": "Plan mode is on."
            })),
        );
        assert!(matches!(
            completed_enter.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem {
                id,
                parent_item_id: None,
                content: ItemContent::PlanModeEntered { reason: Some(text) },
            })] if id == "call_enter" && text == reason
        ));

        // A failed update reverts to a failed ToolCall so the error stays visible.
        let _ = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call_enter_fail",
                "title": "Run enter_plan_mode",
                "kind": "other",
                "status": "in_progress",
                "rawInput": { "reason": "Re-plan" }
            })),
        );
        let failed_enter = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "call_enter_fail",
                "status": "failed",
                "rawOutput": "Already in plan mode"
            })),
        );
        assert!(matches!(
            failed_enter.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem {
                id,
                content: ItemContent::ToolCall {
                    name,
                    status: ItemStatus::Failed,
                    output: Some(output),
                    ..
                },
                ..
            })] if id == "call_enter_fail"
                && name == "enter_plan_mode"
                && output == "Already in plan mode"
        ));

        // An exit_plan_mode call with no plan text falls through as a regular ToolCall.
        let empty_exit = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call_exit_empty",
                "title": "Run exit_plan_mode",
                "kind": "other",
                "status": "completed",
                "rawInput": { "plan": "   " }
            })),
        );
        assert!(matches!(
            empty_exit.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem {
                id,
                content: ItemContent::ToolCall { .. },
                ..
            })] if id == "call_exit_empty"
        ));
    }

    /// `read_file` on an image over `agy acp` 1.5.23 sends only the text
    /// placeholder `"Showing binary file of type image/..."` with no inline
    /// image block; `enrich_events` captures the file from disk, skips
    /// non-image binaries, and does not duplicate inline images.
    #[test]
    fn read_file_image_captures_bytes_from_disk_and_skips_non_images() {
        use base64::Engine as _;

        const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEElEQVR4nGNgYPiPAw0pCQCpcD/BFMrqcwAAAABJRU5ErkJggg==";
        let dir = std::env::temp_dir().join(format!("tcode-agy-img-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let png_path = dir.join("shot.png");
        let pdf_path = dir.join("doc.pdf");
        std::fs::write(
            &png_path,
            base64::engine::general_purpose::STANDARD
                .decode(PNG_B64)
                .unwrap(),
        )
        .unwrap();
        std::fs::write(&pdf_path, b"%PDF-1.4\n").unwrap();

        let dialect = Antigravity::default();
        let mut state = State::new(ProviderKind::Antigravity, dir.clone());
        let _ = state.begin_agent_turn("turn-1");

        let _ = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call_img",
                "title": "File shot.png",
                "kind": "read",
                "status": "in_progress",
                "locations": [{ "path": png_path }],
                "rawInput": { "Path": png_path }
            })),
        );
        let mut completed = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "call_img",
                "status": "completed",
                "rawOutput": "Showing binary file of type image/png",
                "content": [{
                    "type": "content",
                    "content": { "type": "text", "text": "Showing binary file of type image/png" }
                }]
            })),
        );
        smol::block_on(dialect.enrich_events(&dir, &mut completed));
        assert!(matches!(
            completed.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem {
                id,
                content: ItemContent::ToolCall {
                    image_reads,
                    output: Some(output),
                    family: Some(family),
                    ..
                },
                ..
            })] if id == "call_img"
                && output == "Showing binary file of type image/png"
                && matches!(family.as_ref(), crate::ToolFamily::Read { .. })
                && image_reads.len() == 1
                && image_reads[0].media_type == "image/png"
                && image_reads[0].data_base64 == PNG_B64
        ));

        // If ACP already delivered an inline image block, enrichment does not duplicate it.
        let mut inline = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call_inline",
                "title": "File shot.png",
                "kind": "read",
                "status": "completed",
                "locations": [{ "path": png_path }],
                "content": [
                    { "type": "content", "content": { "type": "text", "text": "Showing binary file of type image/png" } },
                    { "type": "content", "content": { "type": "image", "mimeType": "image/png", "data": PNG_B64 } }
                ]
            })),
        );
        smol::block_on(dialect.enrich_events(&dir, &mut inline));
        assert!(matches!(
            inline.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem {
                content: ItemContent::ToolCall { image_reads, .. },
                ..
            })] if image_reads.len() == 1
        ));

        // Non-image binary reads (such as PDF) stay text-only.
        let mut pdf = dialect.session_update(
            &mut state,
            notification(json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call_pdf",
                "title": "File doc.pdf",
                "kind": "read",
                "status": "completed",
                "locations": [{ "path": pdf_path }],
                "rawOutput": "Showing binary file of type application/pdf",
                "content": [{
                    "type": "content",
                    "content": { "type": "text", "text": "Showing binary file of type application/pdf" }
                }]
            })),
        );
        smol::block_on(dialect.enrich_events(&dir, &mut pdf));
        assert!(matches!(
            pdf.as_slice(),
            [AgentEvent::ItemCompleted(ThreadItem {
                content: ItemContent::ToolCall { image_reads, .. },
                ..
            })] if image_reads.is_empty()
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

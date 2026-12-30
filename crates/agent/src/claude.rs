use crate::JsonValueExt as _;
use crate::actor::{self, EventSenderExt as _, SessionActor, TransportOutcome};
use crate::{
    ForkPoint, LaterHistory, RewindFailure, RewindFailureReason, RewindFile, RewindFiles,
    RewindIncomplete, RewindPreview, RewindPreviewResult,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use smol::channel::{Receiver, RecvError, Sender};
use smol::io::{AsyncWrite, BufReader};
use smol::prelude::*;
use smol::process::Stdio;

pub use crate::claude_context::{CONTEXT_WINDOW_SUFFIXES, strip_context_window_suffix};
use crate::claude_goal::GoalTranscript;
use crate::claude_manifest::{CatalogModel, ClaudeCatalog};
use crate::{
    AgentError, AgentEvent, ApprovalDecision, ApprovalKind, ApprovalOption, ApprovalOptionKind,
    ApprovalRequest, AskedQuestion, Attachment, AttachmentKind, CatalogRefresh, DeltaKind,
    FileChange, FileChangeKind, GoalStatus, ItemContent, ItemStatus, LaunchEnv, ModelSpec,
    OptionDescriptor, OptionSelection, PlanStep, ProviderCommand, ProviderCommandKind,
    ProviderKind, ResumeCursor, RewindMode, SearchHit, SearchScope, SessionCommand, SessionHandle,
    SessionOptions, ThreadItem, TokenUsage, ToolFamily, ToolOutput, TurnStatus, UserInputDelivery,
    UserInputOption, WebLink, WorktreeAnswer, WorktreeRequest, selection_bool, selection_str,
};

const STOP_CALLBACK: &str = "tcode-stop";
const PROMPT_CALLBACK: &str = "tcode-prompt";
const WORKTREE_CREATE_CALLBACK: &str = "tcode-worktree-create";
const WORKTREE_REMOVE_CALLBACK: &str = "tcode-worktree-remove";
const SUBAGENT_WORKTREE_PREFIX: &str = "agent-";
const CONTINUATION_PROMPT: &str = "Continue from where you left off.";

fn effective_permission_mode(internal: &str, extra_args: &[String]) -> String {
    let mut effective = internal.to_owned();
    let mut args = extra_args.iter();
    while let Some(arg) = args.next() {
        if arg == "--permission-mode" {
            if let Some(value) = args.next() {
                effective.clone_from(value);
            }
        } else if let Some(value) = arg.strip_prefix("--permission-mode=") {
            effective = value.to_owned();
        }
    }
    effective
}

pub fn config_dir(launch_env: &LaunchEnv) -> Option<PathBuf> {
    launch_env.config_dir(ProviderKind::ClaudeCode, "CLAUDE_CONFIG_DIR", ".claude")
}

pub fn account_file(launch_env: &LaunchEnv) -> Option<PathBuf> {
    account_file_in(
        launch_env.child_path(ProviderKind::ClaudeCode, "CLAUDE_CONFIG_DIR"),
        launch_env.child_home(ProviderKind::ClaudeCode),
    )
}

fn account_file_in(config_dir: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    config_dir.or(home).map(|dir| dir.join(".claude.json"))
}

const INHERITED_CONFIG: [&str; 4] = ["CLAUDE.md", "agents", "commands", "skills"];

pub fn inherit_config(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut ancestors = HashSet::new();
    INHERITED_CONFIG
        .iter()
        .try_for_each(|name| copy_resolved(&from.join(name), &to.join(name), &mut ancestors))?;
    inherit_settings(&from.join("settings.json"), &to.join("settings.json"))
}

pub fn transfer_session(
    from: &LaunchEnv,
    to: &LaunchEnv,
    resume: &ResumeCursor,
) -> std::io::Result<()> {
    let not_found = |what: String| std::io::Error::new(std::io::ErrorKind::NotFound, what);
    let session_id = resume
        .str_field(&["session_id"])
        .filter(|id| is_file_name(id))
        .ok_or_else(|| not_found("the resume cursor names no session".into()))?;
    let (Some(from), Some(to)) = (config_dir(from), config_dir(to)) else {
        return Err(not_found("a profile has no config directory".into()));
    };
    if let (Ok(source), Ok(target)) = (std::fs::canonicalize(&from), std::fs::canonicalize(&to))
        && source == target
    {
        return Ok(());
    }
    let projects = from.join("projects");
    let transcript = format!("{session_id}.jsonl");
    let project = std::fs::read_dir(&projects)
        .map_err(|error| {
            std::io::Error::new(error.kind(), format!("{}: {error}", projects.display()))
        })?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|dir| dir.join(&transcript).is_file())
        .ok_or_else(|| {
            not_found(format!(
                "{} holds no session {session_id}",
                projects.display()
            ))
        })?;
    let target = to
        .join("projects")
        .join(project.file_name().unwrap_or_default());
    if target.join(&transcript).exists() {
        log::info!(
            "claude: replacing session {session_id} in {} with the copy in {}",
            to.display(),
            from.display()
        );
    }
    let mut ancestors = HashSet::new();
    copy_resolved(
        &project.join(session_id),
        &target.join(session_id),
        &mut ancestors,
    )?;
    for dir in ["file-history", "tasks", "session-env"] {
        copy_resolved(
            &from.join(dir).join(session_id),
            &to.join(dir).join(session_id),
            &mut ancestors,
        )?;
    }
    let agent_todos = format!("{session_id}-agent-");
    copy_entries(&from.join("todos"), &to.join("todos"), |name| {
        name.starts_with(&agent_todos) && name.ends_with(".json")
    })?;
    for slug in plan_slugs(&project.join(&transcript))? {
        let agent_plans = format!("{slug}-agent-");
        copy_entries(&from.join("plans"), &to.join("plans"), |name| {
            name.strip_suffix(".md")
                .is_some_and(|stem| stem == slug || stem.starts_with(&agent_plans))
        })?;
    }
    std::fs::create_dir_all(&target)?;
    std::fs::copy(project.join(&transcript), target.join(&transcript))?;
    Ok(())
}

fn is_file_name(name: &str) -> bool {
    Path::new(name).file_name() == Some(std::ffi::OsStr::new(name))
}

fn plan_slugs(transcript: &Path) -> std::io::Result<Vec<String>> {
    let mut slugs = Vec::<String>::new();
    for line in std::fs::read(transcript)?.split(|byte| *byte == b'\n') {
        if !line.windows(6).any(|window| window == b"\"slug\"") {
            continue;
        }
        let Ok(entry) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if let Some(slug) = entry.str_at("slug")
            && !slugs.iter().any(|known| known == slug)
        {
            slugs.push(slug.to_owned());
        }
    }
    Ok(slugs)
}

fn copy_entries(from: &Path, to: &Path, wanted: impl Fn(&str) -> bool) -> std::io::Result<()> {
    let entries = match std::fs::read_dir(from) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    let mut ancestors = HashSet::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_str().is_some_and(&wanted) {
            std::fs::create_dir_all(to)?;
            copy_resolved(&entry.path(), &to.join(entry.file_name()), &mut ancestors)?;
        }
    }
    Ok(())
}

pub(crate) fn copy_resolved(
    from: &Path,
    to: &Path,
    ancestors: &mut HashSet<PathBuf>,
) -> std::io::Result<()> {
    let metadata = match std::fs::metadata(from) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        metadata => metadata?,
    };
    if metadata.is_dir() {
        let canonical = std::fs::canonicalize(from)?;
        if !ancestors.insert(canonical.clone()) {
            return Ok(());
        }
        std::fs::create_dir_all(to)?;
        let copied = std::fs::read_dir(from)?.try_for_each(|entry| {
            let entry = entry?;
            copy_resolved(&entry.path(), &to.join(entry.file_name()), ancestors)
        });
        ancestors.remove(&canonical);
        copied?;
    } else if metadata.is_file() {
        std::fs::copy(from, to)?;
    }
    Ok(())
}

fn inherit_settings(from: &Path, to: &Path) -> std::io::Result<()> {
    let text = match std::fs::read(from) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        text => text?,
    };
    let mut settings: serde_json::Value = serde_json::from_slice(&text)
        .map_err(|error| std::io::Error::other(format!("{}: {error}", from.display())))?;
    if let Some(settings) = settings.as_object_mut() {
        settings.remove("apiKeyHelper");
        if let Some(env) = settings
            .get_mut("env")
            .and_then(serde_json::Value::as_object_mut)
        {
            for key in [
                "ANTHROPIC_API_KEY",
                "ANTHROPIC_AUTH_TOKEN",
                "ANTHROPIC_BASE_URL",
            ] {
                env.remove(key);
            }
        }
    }
    std::fs::write(to, serde_json::to_vec_pretty(&settings)?)
}

pub async fn start(opts: SessionOptions) -> Result<SessionHandle, AgentError> {
    crate::spawn_session(
        ProviderKind::ClaudeCode,
        opts,
        run_actor,
        "claude actor exited before reporting startup status",
    )
    .await
}

async fn run_actor(
    opts: SessionOptions,
    commands: Receiver<SessionCommand>,
    events: Sender<AgentEvent>,
    ready: Sender<Result<(), AgentError>>,
) {
    let mut actor = match ClaudeActor::spawn(opts, events).await {
        Ok(actor) => {
            if ready.send(Ok(())).await.is_err() {
                return;
            }
            actor
        }
        Err(err) => {
            let _ = ready.send(Err(err)).await;
            return;
        }
    };
    for (req, what) in [
        (
            actor.mapper.initialize_request(),
            "register the worktree hooks",
        ),
        (
            actor.mapper.settings_read_request(),
            "ask for the settings in effect",
        ),
    ] {
        if let Err(error) = write_line(&mut actor.stdin, &req).await {
            log::warn!("claude: could not {what}: {error}");
        }
    }
    actor::run(actor, &commands).await;
}

impl ClaudeActor {
    async fn spawn(opts: SessionOptions, events: Sender<AgentEvent>) -> Result<Self, AgentError> {
        let fork_anchor = match &opts.fork {
            Some(ForkPoint::Before { checkpoint_id }) => Some(fork_anchor(
                &opts.resume,
                config_dir(&opts.launch_env).as_deref(),
                checkpoint_id,
            )?),
            Some(ForkPoint::Branch { .. }) => {
                return Err(AgentError::Provider(
                    "Claude Code keeps no branches to go on in".into(),
                ));
            }
            Some(ForkPoint::Tail) | None => None,
        };
        let binary = crate::resolve_binary(opts.binary_path.as_deref(), "claude")?
            .to_string_lossy()
            .into_owned();
        let launch = ClaudeLaunchOptions::resolve(opts.model.as_deref(), &opts.option_selections);
        let launch_permission_mode = opts
            .option_selections
            .iter()
            .find(|selection| selection.id == "permissionMode")
            .and_then(|selection| selection.value.as_str())
            .unwrap_or("default");
        let applied_permission_mode =
            effective_permission_mode(launch_permission_mode, &opts.extra_args);

        let mut cmd = crate::process::async_harness_command(&binary);
        cmd.envs(launch_env(opts.continue_cut_off));
        let instructions_file = opts
            .instructions
            .as_deref()
            .map(|text| crate::process::LaunchFile::write("tcode-claude-instructions", "md", text))
            .transpose()
            .map_err(|err| AgentError::Spawn(format!("writing Tcode's instructions: {err}")))?;
        cmd.args(launch_args(
            launch_permission_mode,
            &launch,
            resume_args(&opts.resume, opts.fork.is_some(), fork_anchor.as_deref()),
            &opts.mcp_servers,
            instructions_file
                .as_ref()
                .map(crate::process::LaunchFile::path),
            &opts.extra_args,
        ));
        log::debug!(
            "claude spawn args: model={:?} effort={:?} settings={:?} permission-mode={} effective-permission-mode={}",
            launch.model_id,
            launch.effort,
            launch.settings_json,
            launch_permission_mode,
            applied_permission_mode,
        );

        cmd.current_dir(&opts.cwd)
            .env_remove("CLAUDECODE")
            .env_remove("CLAUDE_CODE_ENTRYPOINT");
        let crate::process::PipedChild {
            child,
            stdin,
            stdout,
            stderr,
        } = crate::process::spawn_piped_async(
            &mut cmd,
            ProviderKind::ClaudeCode,
            &opts.launch_env,
            Path::new(&binary),
            "claude",
            Some(&opts.processes),
        )?;

        let (transport_tx, transport) = smol::channel::unbounded::<ClaudeTransport>();
        smol::spawn({
            let transport_tx = transport_tx.clone();
            async move {
                let _instructions = instructions_file;
                let mut lines = BufReader::new(stdout).lines();
                while let Some(line) = lines.next().await {
                    match line {
                        Ok(line) if line.trim().is_empty() => continue,
                        Ok(line) => {
                            if transport_tx
                                .send(ClaudeTransport::Line(line))
                                .await
                                .is_err()
                            {
                                return;
                            }
                        }
                        Err(e) => {
                            log::warn!("claude: stdout read error: {e}");
                            break;
                        }
                    }
                }
                let _ = transport_tx.send(ClaudeTransport::Eof).await;
            }
        })
        .detach();

        let (tail_tx, tail_rx) = smol::channel::unbounded::<SubagentTailNotice>();
        smol::spawn(async move {
            while let Ok(notice) = tail_rx.recv().await {
                if transport_tx
                    .send(ClaudeTransport::Tail(notice))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        let stderr_tail = crate::process::StderrTail::default();
        let stderr_task = smol::spawn(crate::process::StderrTail::drain_async(
            Some(stderr_tail.clone()),
            stderr,
            "claude[stderr]",
            true,
        ));

        let mut mapper = Mapper::new_configured(applied_permission_mode);
        mapper.applied_settings = launch;
        mapper.prompt_suggestions = opts.prompt_suggestions;
        mapper.continuation = opts.continue_cut_off.then_some(Continuation::Asked);
        mapper.launch_cwd = Some(opts.cwd.clone());
        mapper.cwd = Some(opts.cwd);
        mapper.worktrees = opts.worktrees;
        Ok(Self {
            clock: opts.clock,
            child,
            stdin,
            transport,
            events,
            mapper,
            claude_dir: config_dir(&opts.launch_env),
            resumed: opts.resume.is_some(),
            tailers: HashMap::new(),
            tail_user_rows: HashMap::new(),
            tail_tx,
            goal: None,
            goal_poll: None,
            provider_exited: false,
            stderr_tail,
            stderr_task,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Continuation {
    Asked,
    Running,
}

fn launch_env(continue_cut_off: bool) -> Vec<(&'static str, &'static str)> {
    let mut env = vec![
        ("CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING", "true"),
        ("CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS", "1"),
    ];
    if continue_cut_off {
        env.extend([
            ("CLAUDE_CODE_RESUME_INTERRUPTED_TURN", "1"),
            ("CLAUDE_CODE_RESUME_SHOWS_CUT_OFF_CALLS", "1"),
        ]);
    }
    env
}

fn launch_args(
    permission_mode: &str,
    launch: &ClaudeLaunchOptions,
    resume: Vec<String>,
    mcp_servers: &[crate::McpRegistration],
    instructions: Option<&Path>,
    extra_args: &[String],
) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = [
        "--print",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
        "--verbose",
        "--permission-prompt-tool",
        "stdio",
        "--permission-mode",
        permission_mode,
        "--allow-dangerously-skip-permissions",
        "--replay-user-messages",
        "--include-hook-events",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    for (flag, value) in [
        ("--model", &launch.model_id),
        ("--effort", &launch.effort),
        ("--settings", &launch.settings_json),
    ] {
        if let Some(value) = value {
            args.extend([flag.into(), value.into()]);
        }
    }
    args.extend(resume.into_iter().map(Into::into));
    args.extend(mcp_args(mcp_servers).into_iter().map(Into::into));
    if let Some(path) = instructions {
        args.extend(["--append-system-prompt-file".into(), path.into()]);
    }
    args.extend(extra_args.iter().map(Into::into));
    args
}

const USAGE_EXIT_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

fn side_answer(response: &Value) -> Result<crate::SideAnswer, String> {
    if response.str_at("subtype") == Some("error") {
        return Err(response
            .str_owned("error")
            .unwrap_or_else(|| response.get("error").unwrap_or(response).to_string()));
    }
    Ok(crate::SideAnswer {
        text: response
            .str_ptr("/response/response")
            .map(str::to_owned)
            .filter(|text| !text.trim().is_empty()),
        instructions: None,
    })
}

fn usage_response(response: &Value) -> Result<Value, AgentError> {
    if response.str_at("subtype") == Some("error") {
        let error = response
            .str_owned("error")
            .unwrap_or_else(|| response.get("error").unwrap_or(response).to_string());
        return Err(AgentError::Provider(error));
    }
    response
        .get("response")
        .cloned()
        .ok_or_else(|| AgentError::Protocol("Claude usage response omitted response".into()))
}

pub async fn read_usage(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
) -> Result<Value, AgentError> {
    let binary = crate::resolve_binary(binary_path.as_deref(), "claude")?;
    let binary_display = binary.to_string_lossy().into_owned();
    let mut cmd = crate::process::async_harness_command(&binary);
    cmd.arg("--print")
        .arg("--input-format")
        .arg("stream-json")
        .arg("--output-format")
        .arg("stream-json")
        .arg("--verbose")
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env_remove("CLAUDECODE")
        .env_remove("CLAUDE_CODE_ENTRYPOINT");
    for (key, value) in launch_env.pairs(ProviderKind::ClaudeCode) {
        cmd.env(key, value);
    }

    let mut child = cmd
        .spawn_async()
        .map_err(|err| AgentError::Spawn(format!("spawning `{binary_display}`: {err}")))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| AgentError::Spawn("child stdin missing".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AgentError::Spawn("child stdout missing".into()))?;

    write_line(
        &mut stdin,
        &json!({
            "type": "control_request",
            "request_id": "usage-1",
            "request": { "subtype": "get_usage" }
        }),
    )
    .await?;

    let read_response = async {
        let mut lines = BufReader::new(stdout).lines();
        while let Some(line) = lines.next().await {
            let line = line.map_err(AgentError::Io)?;
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message.str_at("type") != Some("control_response") {
                continue;
            }
            let Some(response) = message.get("response") else {
                continue;
            };
            if response.str_at("request_id") != Some("usage-1") {
                continue;
            }
            return usage_response(response);
        }
        Err(AgentError::Protocol(
            "Claude stdout closed before usage response".into(),
        ))
    };

    let result = smol::future::or(async { Some(read_response.await) }, async {
        smol::Timer::after(std::time::Duration::from_secs(20)).await;
        None
    })
    .await
    .unwrap_or_else(|| {
        Err(AgentError::Protocol(
            "Claude usage request timed out".into(),
        ))
    });

    let _ = stdin.close().await;
    drop(stdin);
    let exited = smol::future::or(async { child.status().await.is_ok() }, async {
        smol::Timer::after(USAGE_EXIT_GRACE).await;
        false
    })
    .await;
    if !exited {
        let _ = child.kill();
        let _ = child.status().await;
    }
    result
}

fn mcp_args(registrations: &[crate::McpRegistration]) -> Vec<String> {
    if registrations.is_empty() {
        Vec::new()
    } else {
        vec![
            "--mcp-config".into(),
            crate::claude_mcp_config_json(registrations),
        ]
    }
}

#[derive(Clone, Debug, Default)]
struct ClaudeLaunchOptions {
    model: Option<String>,
    effort_value: Option<String>,
    model_id: Option<String>,
    effort: Option<String>,
    settings_json: Option<String>,
    thinking: Option<bool>,
    fast_mode: bool,
    ultracode: bool,
    auto_compact_window: Option<u64>,
    native_window: bool,
}

fn launch_settings_json(
    thinking: Option<bool>,
    fast_mode: bool,
    ultracode: bool,
    auto_compact_window: Option<u64>,
) -> Option<String> {
    let mut settings = serde_json::Map::new();
    if let Some(thinking) = thinking {
        settings.insert("alwaysThinkingEnabled".into(), json!(thinking));
    }
    if fast_mode {
        settings.insert("fastMode".into(), json!(true));
    }
    if ultracode {
        settings.insert("ultracode".into(), json!(true));
    }
    if let Some(window) = auto_compact_window {
        settings.insert("autoCompactWindow".into(), json!(window));
    }
    (!settings.is_empty())
        .then(|| serde_json::to_string(&Value::Object(settings)).unwrap_or_default())
}

impl ClaudeLaunchOptions {
    fn resolve(model: Option<&str>, selections: &[OptionSelection]) -> Self {
        Self::resolve_with(&crate::claude_manifest::current(), model, selections)
    }

    fn resolve_with(
        catalog: &ClaudeCatalog,
        model: Option<&str>,
        selections: &[OptionSelection],
    ) -> Self {
        let entry = model.and_then(|model| catalog.model(model));
        let spec = entry.map(|entry| &entry.spec);
        let raw_effort = selection_str(selections, crate::EFFORT_OPTION_ID);
        let resolved_effort = resolve_claude_effort(spec, raw_effort.as_deref());
        let ultracode = resolved_effort.as_deref() == Some("ultracode");
        let effort = match (entry, resolved_effort.as_deref()) {
            (Some(entry), Some(effort)) => entry.cli_effort(effort),
            _ => None,
        };

        let window = catalog.resolved_context_window(model.unwrap_or_default(), selections);
        let model_id = model.map(|model| {
            let base = spec.map_or_else(
                || model.split('[').next().unwrap_or(model),
                |spec| spec.id.as_str(),
            );
            let suffix = entry.map_or("", |entry| entry.context_window_suffix(window));
            format!("{base}{suffix}")
        });
        let largest = entry.and_then(CatalogModel::largest_context_window);
        let chosen = selections
            .iter()
            .find(|selection| selection.id == crate::context_window::OPTION_ID)
            .and_then(|selection| crate::context_window::parse_tokens(&selection.value))
            .is_some();
        let auto_compact_window =
            largest.and_then(|largest| (chosen || window < largest).then_some(window));

        let fast_supported = spec.is_some_and(|spec| has_boolean_option(spec, "fastMode"));
        let thinking_supported = spec.is_some_and(|spec| has_boolean_option(spec, "thinking"));
        let fast_mode = fast_supported && selection_bool(selections, "fastMode") == Some(true);
        let thinking = if thinking_supported {
            selection_bool(selections, "thinking")
        } else {
            None
        };

        let settings_json =
            launch_settings_json(thinking, fast_mode, ultracode, auto_compact_window);

        ClaudeLaunchOptions {
            model: model.map(str::to_owned),
            effort_value: resolved_effort.clone(),
            model_id,
            effort,
            settings_json,
            thinking,
            fast_mode,
            ultracode,
            auto_compact_window,
            native_window: largest.is_some_and(|largest| window < largest)
                && entry.and_then(CatalogModel::default_context_window) == Some(window),
        }
    }

    fn flag_changes(&self, target: &Self) -> serde_json::Map<String, Value> {
        let mut flags = serde_json::Map::new();
        if self.effort != target.effort {
            flags.insert("effortLevel".into(), json!(target.effort));
        }
        if self.fast_mode != target.fast_mode {
            flags.insert("fastMode".into(), json!(target.fast_mode.then_some(true)));
        }
        if self.ultracode != target.ultracode {
            flags.insert("ultracode".into(), json!(target.ultracode));
        }
        flags
    }

    fn needs_restart_for(&self, target: &Self) -> bool {
        let window_is_kept = self.auto_compact_window == target.auto_compact_window
            || (self.auto_compact_window.is_none() && target.native_window);
        self.thinking != target.thinking || !window_is_kept
    }
}

struct PendingSettings {
    request_id: String,
    target: ClaudeLaunchOptions,
    flags: Option<Value>,
}

const GOAL_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(400);
const SUBAGENT_TAIL_POLL: std::time::Duration = std::time::Duration::from_millis(400);
const GOAL_POLL_WINDOW: std::time::Duration = std::time::Duration::from_secs(3);

fn fork_anchor(
    resume: &Option<ResumeCursor>,
    claude_dir: Option<&Path>,
    checkpoint_id: &str,
) -> Result<String, AgentError> {
    let session_id = resume
        .as_ref()
        .and_then(|cursor| cursor.str_field(&["session_id"]))
        .ok_or_else(|| AgentError::Protocol("Claude Code fork without a session".into()))?;
    let transcript = claude_dir
        .and_then(|dir| crate::claude_goal::find_session_transcript(dir, session_id))
        .ok_or_else(|| {
            AgentError::Provider(format!("Claude Code has no transcript of {session_id}"))
        })?;
    let file = std::fs::File::open(&transcript)
        .map_err(|err| AgentError::Provider(format!("{}: {err}", transcript.display())))?;
    let entry = std::io::BufRead::lines(std::io::BufReader::new(file))
        .map_while(Result::ok)
        .filter(|line| line.contains(checkpoint_id))
        .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
        .find(|entry| entry.str_at("uuid") == Some(checkpoint_id))
        .ok_or_else(|| {
            AgentError::Provider(format!(
                "message {checkpoint_id} is not in Claude Code's transcript of {session_id}"
            ))
        })?;
    entry.str_owned("parentUuid").ok_or_else(|| {
        AgentError::Provider("Claude Code cannot fork before a session's first message".into())
    })
}

fn resume_args(
    resume: &Option<ResumeCursor>,
    fork: bool,
    fork_anchor: Option<&str>,
) -> Vec<String> {
    let Some(session_id) = resume
        .as_ref()
        .and_then(|cursor| cursor.str_field(&["session_id"]))
        .map(str::to_owned)
    else {
        return Vec::new();
    };
    let mut args = vec!["--resume".into(), session_id];
    if fork {
        args.push("--fork-session".into());
    }
    if let Some(anchor) = fork_anchor {
        args.extend(["--resume-session-at".into(), anchor.to_owned()]);
    }
    args
}

enum ClaudeTransport {
    Line(String),
    Eof,
    Tail(SubagentTailNotice),
}

struct ClaudeActor {
    clock: crate::Clock,
    child: crate::process::ProcessTree<smol::process::Child>,
    stdin: smol::process::ChildStdin,
    transport: Receiver<ClaudeTransport>,
    events: Sender<AgentEvent>,
    mapper: Mapper,
    claude_dir: Option<PathBuf>,
    resumed: bool,
    tailers: HashMap<String, Sender<TailControl>>,
    tail_user_rows: HashMap<String, u64>,
    tail_tx: Sender<SubagentTailNotice>,
    goal: Option<GoalTranscript>,
    goal_poll: Option<(std::time::Instant, std::time::Instant)>,
    provider_exited: bool,
    stderr_tail: crate::process::StderrTail,
    stderr_task: smol::Task<()>,
}

impl SessionActor for ClaudeActor {
    type TransportItem = ClaudeTransport;

    fn transport(&self) -> &Receiver<Self::TransportItem> {
        &self.transport
    }

    fn events(&self) -> &Sender<AgentEvent> {
        &self.events
    }

    fn clock(&self) -> &crate::Clock {
        &self.clock
    }

    fn command_failure_reason(&self) -> &'static str {
        "provider stdin write failed"
    }

    fn wake_at(&self) -> Option<std::time::Instant> {
        self.goal_poll.map(|(next, _)| next)
    }

    async fn wake(&mut self) -> Result<(), String> {
        if let Some(mut reader) = self.goal.take() {
            let (reader, changed) = crate::process::unblock(move || {
                let changed = reader.read_appended();
                (reader, changed)
            })
            .await;
            self.goal = Some(reader);
            if let Some(goal) = changed {
                self.events.emit(AgentEvent::GoalUpdated { goal }).await;
            }
        }
        let now = self.clock.now();
        self.goal_poll = self
            .goal_poll
            .filter(|(_, until)| now < *until)
            .map(|(_, until)| (now + GOAL_POLL_INTERVAL, until));
        Ok(())
    }

    async fn handle_command(&mut self, command: SessionCommand) -> Result<(), String> {
        match command {
            SessionCommand::SendTurn {
                delivery_id,
                text,
                options: _,
                attachments,
            } => {
                let msg = user_message(&text, &attachments);
                if write_turn_message(&mut self.stdin, &msg, delivery_id, &self.events)
                    .await
                    .is_err()
                {
                    return Err("failed to write turn to provider stdin".into());
                }
                let turn_id = self.mapper.start_turn();
                self.events.emit(AgentEvent::TurnStarted { turn_id }).await;
            }
            SessionCommand::Interrupt => {
                let msg = self.mapper.interrupt_request();
                let _ = write_line(&mut self.stdin, &msg).await;
            }
            SessionCommand::Compact => return self.slash_command_turn("/compact").await,
            SessionCommand::SetGoal {
                objective: Some(objective),
                status: None | Some(GoalStatus::Active),
            } => return self.slash_command_turn(&format!("/goal {objective}")).await,
            SessionCommand::SetGoal { .. } => {}
            SessionCommand::ClearGoal
                if self
                    .goal
                    .as_ref()
                    .and_then(|reader| reader.goal())
                    .is_some_and(|goal| {
                        matches!(goal.status, GoalStatus::Complete | GoalStatus::Blocked)
                    }) =>
            {
                if let Some(reader) = &mut self.goal {
                    reader.dismiss();
                }
                self.events
                    .emit(AgentEvent::GoalUpdated { goal: None })
                    .await;
            }
            SessionCommand::ClearGoal => return self.slash_command_turn("/goal clear").await,
            SessionCommand::RespondApproval {
                request_id,
                decision,
            } => {
                let response = self
                    .mapper
                    .build_approval_response(&request_id, decision.clone());
                resolve_response(
                    &mut self.stdin,
                    &self.events,
                    request_id,
                    decision,
                    response,
                    |request_id, decision| AgentEvent::ApprovalResolved {
                        request_id,
                        decision,
                    },
                )
                .await;
            }
            SessionCommand::RespondUserInput {
                request_id,
                answers,
            } => {
                let response = self.mapper.build_user_input_response(&request_id, &answers);
                resolve_response(
                    &mut self.stdin,
                    &self.events,
                    request_id,
                    answers,
                    response,
                    |request_id, answers| AgentEvent::UserInputResolved {
                        request_id,
                        answers,
                    },
                )
                .await;
            }
            SessionCommand::SetOption { id, value } if id == "permissionMode" => {
                if let Some(mode) = value.as_str() {
                    let msg = self.mapper.set_permission_mode_request_str(mode);
                    if write_line(&mut self.stdin, &msg).await.is_err() {
                        if let Some(request_id) = msg.str_at("request_id") {
                            self.mapper.pending_permission_modes.remove(request_id);
                        }
                        self.events
                            .warn(format!(
                                "claude: failed to write permission-mode switch for {mode}"
                            ))
                            .await;
                    }
                }
            }
            SessionCommand::SetOption { .. } => {}
            SessionCommand::StopBackgroundTask { task_id } => {
                for request in self.mapper.stop_task_requests(task_id) {
                    let _ = write_line(&mut self.stdin, &request).await;
                }
            }
            SessionCommand::MoveToBackground { item_id } => {
                let request = self.mapper.move_to_background_request(item_id);
                let _ = write_line(&mut self.stdin, &request).await;
            }
            SessionCommand::ApplySettings {
                model,
                option_selections,
            } => {
                let target = ClaudeLaunchOptions::resolve(model.as_deref(), &option_selections);
                let answer = match self.mapper.begin_settings(target) {
                    Ok(Some(request)) if write_line(&mut self.stdin, &request).await.is_err() => {
                        self.mapper.pending_settings = None;
                        Some(false)
                    }
                    Ok(Some(_)) => None,
                    Ok(None) => Some(true),
                    Err(()) => Some(false),
                };
                if let Some(applied) = answer {
                    self.events
                        .emit(AgentEvent::SettingsApplied { applied })
                        .await;
                }
            }
            command @ SessionCommand::UndoRewind { .. } => {
                if let Some(event) = command
                    .rewind_refusal(RewindFailure::new(RewindFailureReason::Unsupported, None))
                {
                    self.events.emit(event).await;
                }
            }
            SessionCommand::PreviewRewind {
                checkpoint_id,
                mode,
            } => {
                let failure = match self.mapper.begin_preview(checkpoint_id.clone(), mode) {
                    Some(request) => {
                        write_line(&mut self.stdin, &request)
                            .await
                            .err()
                            .map(|error| {
                                RewindFailure::new(
                                    RewindFailureReason::ProcessGone,
                                    error.to_string(),
                                )
                            })
                    }
                    None => {
                        self.events
                            .emit(AgentEvent::RewindPreviewed {
                                checkpoint_id: checkpoint_id.clone(),
                                mode,
                                result: RewindPreviewResult::Ready(RewindPreview::default()),
                            })
                            .await;
                        None
                    }
                };
                if let Some(failure) = failure {
                    self.events
                        .emit(AgentEvent::RewindPreviewed {
                            checkpoint_id,
                            mode,
                            result: RewindPreviewResult::Refused(failure),
                        })
                        .await;
                }
            }
            SessionCommand::Rewind {
                checkpoint_id,
                mode,
                last_message,
            } => {
                let request = self
                    .mapper
                    .begin_rewind(checkpoint_id.clone(), mode, last_message);
                if write_line(&mut self.stdin, &request).await.is_err() {
                    self.events
                        .emit(AgentEvent::RewindFailed {
                            checkpoint_id,
                            mode,
                            failure: RewindFailure::new(
                                RewindFailureReason::ProcessGone,
                                "failed to write rewind request to provider stdin".to_owned(),
                            ),
                        })
                        .await;
                }
            }
            SessionCommand::Steer {
                request_id,
                text,
                attachments,
            } => {
                let mut msg = user_message(&text, &attachments);
                let uuid = uuid::Uuid::new_v4().to_string();
                msg["uuid"] = json!(uuid);
                if write_steering_message(
                    &mut self.stdin,
                    &msg,
                    request_id.clone(),
                    &mut self.mapper,
                    &self.events,
                )
                .await
                {
                    self.mapper.steer_uuids.insert(uuid, request_id);
                }
            }
            SessionCommand::RetryTurn { .. }
            | SessionCommand::MoveTo { .. }
            | SessionCommand::Suspend
            | SessionCommand::Shutdown => {}
            SessionCommand::RespondWorktree { request_id, answer } => {
                match self.mapper.worktree_response(&request_id, &answer) {
                    Some((response, request)) => {
                        if write_line(&mut self.stdin, &response).await.is_ok() {
                            self.events
                                .emit(AgentEvent::WorktreeResolved {
                                    request_id,
                                    request,
                                    answer,
                                })
                                .await;
                        }
                    }
                    None => log::debug!("claude: worktree answer for unknown request {request_id}"),
                }
            }
            SessionCommand::ReadBackgroundOutput { task_id, reply } => {
                let msg = self
                    .mapper
                    .read_task_output(&task_id, tasks::OutputReader::Client(reply));
                if write_line(&mut self.stdin, &msg).await.is_err()
                    && let Some(request_id) = msg.str_at("request_id")
                {
                    self.mapper.pending_task_outputs.remove(request_id);
                }
            }
            SessionCommand::AskSideQuestion { question, reply } => {
                let msg = self.mapper.ask_side_question(question, reply);
                if write_line(&mut self.stdin, &msg).await.is_err()
                    && let Some(request_id) = msg.str_at("request_id")
                {
                    self.mapper.pending_side_questions.remove(request_id);
                }
            }
            SessionCommand::ReadAccountUsage { reply } => {
                let msg = self
                    .mapper
                    .control_request(json!({ "subtype": "get_usage" }));
                if let Some(request_id) = msg.str_at("request_id") {
                    self.mapper
                        .pending_usage_reads
                        .insert(request_id.to_owned(), reply);
                }
                if write_line(&mut self.stdin, &msg).await.is_err()
                    && let Some(request_id) = msg.str_at("request_id")
                {
                    self.mapper.pending_usage_reads.remove(request_id);
                }
            }
        }
        Ok(())
    }

    async fn handle_transport(
        &mut self,
        item: Result<Self::TransportItem, RecvError>,
    ) -> TransportOutcome {
        match item {
            Ok(ClaudeTransport::Tail(notice)) => {
                if notice.stopped {
                    self.tailers.remove(&notice.parent_id);
                    self.tail_user_rows
                        .insert(notice.parent_id.clone(), notice.user_rows);
                }
                for ev in self.mapper.on_tail_notice(notice) {
                    self.events.emit(ev).await;
                }
                process_tail_requests(
                    self.mapper.take_tail_requests(),
                    &mut self.tailers,
                    &self.tail_user_rows,
                    self.claude_dir.as_deref(),
                    &self.clock,
                    &self.tail_tx,
                )
                .await;
                TransportOutcome::Continue
            }
            Ok(ClaudeTransport::Line(line)) => {
                let events = match serde_json::from_str::<Value>(&line) {
                    Ok(msg) => {
                        self.mapper
                            .on_wire_message(msg, self.claude_dir.as_deref())
                            .await
                    }
                    Err(e) => {
                        log::debug!("claude: non-JSON stdout line ({e}): {line}");
                        Vec::new()
                    }
                };
                for ev in events {
                    self.events.emit(ev).await;
                }
                for write in self.mapper.take_outgoing() {
                    let _ = write_line(&mut self.stdin, &write).await;
                }
                if let (Some(root), Some(session_id)) =
                    (&self.claude_dir, self.mapper.session_id.as_deref())
                {
                    if self
                        .goal
                        .as_ref()
                        .is_none_or(|reader| reader.session_id() != session_id)
                    {
                        self.goal = Some(GoalTranscript::new(
                            root.clone(),
                            session_id.to_owned(),
                            self.resumed,
                        ));
                    }
                    let now = self.clock.now();
                    let next = self.goal_poll.map_or(now, |(next, _)| next);
                    self.goal_poll = Some((next, now + GOAL_POLL_WINDOW));
                }
                process_tail_requests(
                    self.mapper.take_tail_requests(),
                    &mut self.tailers,
                    &self.tail_user_rows,
                    self.claude_dir.as_deref(),
                    &self.clock,
                    &self.tail_tx,
                )
                .await;
                TransportOutcome::Continue
            }
            Ok(ClaudeTransport::Eof) | Err(_) => {
                self.provider_exited = true;
                TransportOutcome::Closed(match self.child.exit_status() {
                    Some(status) => format!("claude exited with {status}"),
                    None => "claude closed stdout".into(),
                })
            }
        }
    }

    async fn settle_shutdown(&mut self) {
        let _ = self.stdin.close().await;
        let _ = self.child.kill();
    }

    async fn suspend(&mut self) -> smol::Task<()> {
        self.mapper.stopping = true;
        self.child.terminate();
        self.child.exited()
    }

    async fn teardown(mut self, reason: Option<String>) -> Option<String> {
        let _ = self.stdin.close().await;
        for control in self.tailers.into_values() {
            let _ = control.send(TailControl::Stop).await;
        }
        for ev in self.mapper.take_pending_subagent_terminals() {
            self.events.emit(ev).await;
        }
        let _ = self.child.kill();
        let _ = self.child.status().await;
        smol::future::or(self.stderr_task, async {
            smol::Timer::after(std::time::Duration::from_millis(500)).await;
        })
        .await;
        reason.map(|base| {
            if self.provider_exited {
                self.stderr_tail.append_to(base, "\nstderr:\n")
            } else {
                base
            }
        })
    }
}

pub(crate) struct SubagentTailNotice {
    pub(crate) parent_id: String,
    pub(crate) events: Vec<AgentEvent>,
    pub(crate) model: Option<(Option<String>, Option<String>)>,
    pub(crate) user_rows: u64,
    pub(crate) stopped: bool,
}

pub(crate) enum TailControl {
    Follow(String),
    PreferPath(PathBuf),
    Drain,
    Stop,
}

async fn process_tail_requests(
    requests: Vec<TailRequest>,
    tailers: &mut HashMap<String, smol::channel::Sender<TailControl>>,
    user_rows: &HashMap<String, u64>,
    claude_dir: Option<&Path>,
    clock: &crate::Clock,
    tail_tx: &smol::channel::Sender<SubagentTailNotice>,
) {
    for request in requests {
        match request {
            TailRequest::Follow {
                parent_id,
                task_id,
                session_id: _,
            } if tailers.contains_key(&parent_id) => {
                if let Some(control) = tailers.get(&parent_id) {
                    let _ = control.send(TailControl::Follow(task_id)).await;
                }
            }
            TailRequest::Start {
                parent_id,
                task_id,
                session_id,
            }
            | TailRequest::Follow {
                parent_id,
                task_id,
                session_id,
            } => {
                if tailers.contains_key(&parent_id) {
                    continue;
                }
                let (control_tx, control_rx) = smol::channel::unbounded();
                tailers.insert(parent_id.clone(), control_tx);
                let claude_dir = claude_dir.map(Path::to_path_buf);
                let notices = tail_tx.clone();
                let user_rows = user_rows.get(&parent_id).copied().unwrap_or_default();
                smol::spawn(run_subagent_tail(
                    TailSubject {
                        parent_id,
                        task_id,
                        session_id,
                        user_rows,
                    },
                    claude_dir,
                    clock.clone(),
                    control_rx,
                    notices,
                ))
                .detach();
            }
            TailRequest::PreferPath { parent_id, path } => {
                if let Some(control) = tailers.get(&parent_id) {
                    let _ = control.send(TailControl::PreferPath(path)).await;
                }
            }
            TailRequest::Drain { parent_id } => {
                if let Some(control) = tailers.get(&parent_id) {
                    let _ = control.send(TailControl::Drain).await;
                }
            }
            TailRequest::Stop { parent_id } => {
                if let Some(control) = tailers.get(&parent_id) {
                    let _ = control.send(TailControl::Stop).await;
                }
            }
        }
    }
}

pub(crate) struct TailSubject {
    pub(crate) parent_id: String,
    pub(crate) task_id: String,
    pub(crate) session_id: String,
    pub(crate) user_rows: u64,
}

pub(crate) async fn run_subagent_tail(
    subject: TailSubject,
    claude_dir: Option<PathBuf>,
    clock: crate::Clock,
    controls: smol::channel::Receiver<TailControl>,
    notices: smol::channel::Sender<SubagentTailNotice>,
) {
    let TailSubject {
        parent_id,
        mut task_id,
        session_id,
        user_rows,
    } = subject;
    let mut reader: Option<crate::subagent_tail::TailReader> = None;
    let mut following = false;
    let mut draining_until = None;
    let mut previous_until = None;
    let mut stopping = false;
    let mut woken = None;
    loop {
        for control in woken
            .take()
            .into_iter()
            .chain(std::iter::from_fn(|| controls.try_recv().ok()))
        {
            match control {
                TailControl::Follow(next) => {
                    task_id = next;
                    following = reader.is_some();
                    draining_until = None;
                }
                TailControl::PreferPath(preferred) if reader.is_none() || following => {
                    if follow(&mut reader, preferred, &parent_id, user_rows) {
                        previous_until = Some(clock.now() + SUBAGENT_TAIL_POLL);
                    }
                    following = false;
                }
                TailControl::PreferPath(_) => {}
                TailControl::Drain => {
                    draining_until.get_or_insert(clock.now() + SUBAGENT_TAIL_POLL);
                }
                TailControl::Stop => stopping = true,
            }
        }
        let now = clock.now();
        stopping |= draining_until.is_some_and(|until| now >= until);
        if (reader.is_none() || following)
            && let Some(root) = &claude_dir
            && let Some(found) =
                crate::subagent_tail::find_transcript(root, &session_id, &task_id, &parent_id)
        {
            if follow(&mut reader, found, &parent_id, user_rows) {
                previous_until = Some(now + SUBAGENT_TAIL_POLL);
            }
            following = false;
        }
        let mut notice = SubagentTailNotice {
            parent_id: parent_id.clone(),
            events: Vec::new(),
            model: None,
            user_rows,
            stopped: stopping,
        };
        if let Some(reader) = &mut reader {
            match reader.read_appended() {
                Ok(mapped) => {
                    notice.events = mapped;
                    notice.model = reader.take_model();
                }
                Err(err) => log::debug!("claude subagent tail read failed: {err}"),
            }
            if previous_until.is_some_and(|until| now >= until) {
                reader.retire_previous();
                previous_until = None;
            }
            notice.user_rows = reader.user_rows();
        }
        if (stopping || !notice.events.is_empty() || notice.model.is_some())
            && notices.send(notice).await.is_err()
        {
            return;
        }
        if stopping {
            return;
        }
        let due = clock.timer_at(clock.now() + SUBAGENT_TAIL_POLL);
        woken = smol::future::or(
            async { Some(controls.recv().await.unwrap_or(TailControl::Stop)) },
            async {
                due.await;
                None
            },
        )
        .await;
    }
}

fn follow(
    reader: &mut Option<crate::subagent_tail::TailReader>,
    path: PathBuf,
    parent_id: &str,
    user_rows: u64,
) -> bool {
    match reader {
        Some(reader) => {
            reader.follow(path);
            true
        }
        None => {
            *reader = Some(crate::subagent_tail::TailReader::new(
                path, parent_id, user_rows,
            ));
            false
        }
    }
}

impl ClaudeActor {
    async fn slash_command_turn(&mut self, command: &str) -> Result<(), String> {
        if write_line(&mut self.stdin, &user_message(command, &[]))
            .await
            .is_err()
        {
            return Err(format!("failed to write {command} to provider stdin"));
        }
        let turn_id = self.mapper.start_turn();
        self.events.emit(AgentEvent::TurnStarted { turn_id }).await;
        Ok(())
    }
}

async fn resolve_response<T>(
    stdin: &mut smol::process::ChildStdin,
    event_tx: &smol::channel::Sender<AgentEvent>,
    request_id: String,
    value: T,
    response: Option<Value>,
    resolved: impl FnOnce(String, T) -> AgentEvent,
) {
    if let Some(response) = response {
        let _ = write_line(stdin, &response).await;
        let _ = event_tx.send(resolved(request_id, value)).await;
    } else {
        log::debug!("claude: response for unknown request {request_id}");
    }
}

fn control_response(request_id: &str, body: Value) -> Value {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": request_id,
            "response": body,
        }
    })
}

fn control_error(request_id: &str, error: &str) -> Value {
    json!({
        "type": "control_response",
        "response": { "subtype": "error", "request_id": request_id, "error": error },
    })
}

async fn write_turn_message<W: AsyncWrite + Unpin>(
    stdin: &mut W,
    message: &Value,
    delivery_id: u64,
    event_tx: &smol::channel::Sender<AgentEvent>,
) -> std::io::Result<()> {
    write_line(stdin, message).await?;
    let _ = event_tx
        .send(AgentEvent::TurnAccepted { delivery_id })
        .await;
    Ok(())
}

async fn write_steering_message<W: AsyncWrite + Unpin>(
    stdin: &mut W,
    message: &Value,
    request_id: String,
    mapper: &mut Mapper,
    event_tx: &smol::channel::Sender<AgentEvent>,
) -> bool {
    if write_line(stdin, message).await.is_err() {
        let _ = event_tx
            .send(AgentEvent::Error {
                message: "failed to write steering message to provider stdin".into(),
                fatal: true,
            })
            .await;
        false
    } else {
        mapper.pending_steers.push_back(request_id);
        true
    }
}

fn rewind_files(result: &Value) -> RewindFiles {
    RewindFiles {
        files: result
            .array_at("filesChanged")
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(RewindFile::path)
            .collect(),
        insertions: result.u64_at("insertions"),
        deletions: result.u64_at("deletions"),
        skipped_links: result.u64_at("skippedLinks").unwrap_or_default(),
    }
}

fn files_failure(error: Option<String>) -> RewindFailure {
    let reason = match error.as_deref() {
        Some(error) if error.contains("No file checkpoint") => {
            RewindFailureReason::NothingToRestore
        }
        Some(error) if error.contains("not enabled") => RewindFailureReason::Unsupported,
        _ => RewindFailureReason::Other,
    };
    RewindFailure::new(reason, error)
}

fn conversation_refusal(reason: Option<&str>) -> RewindFailureReason {
    match reason {
        Some("commands_queued" | "prompt_pending") => RewindFailureReason::Busy,
        Some("turn_running") => RewindFailureReason::TurnRunning,
        Some("target_not_found") => RewindFailureReason::TargetNotFound,
        Some("stale_target" | "unseen_later_turn" | "state_changed") => {
            RewindFailureReason::ConversationChanged
        }
        Some(
            "poll_tool_result_target"
            | "target_splits_tool_call"
            | "delivered_poll_events_in_range",
        ) => RewindFailureReason::CannotCutHere,
        Some("persist_failed") => RewindFailureReason::SaveFailed,
        Some("usage_limited") => RewindFailureReason::UsageLimited,
        Some("expired") => RewindFailureReason::Expired,
        _ => RewindFailureReason::Other,
    }
}

async fn write_line<W: AsyncWrite + Unpin>(stdin: &mut W, value: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_string(value).unwrap_or_default();
    line.push('\n');
    stdin.write_all(line.as_bytes()).await?;
    stdin.flush().await
}

const INTERRUPTION_MARKERS: [&str; 7] = [
    "[Request interrupted by user]",
    "[Request interrupted: the session ended before this agent finished. Nobody asked it to stop.]",
    "[Agent call interrupted: the process running this conversation stopped before this agent finished, so it returned no result. Nobody asked it to stop.]",
    "[Tool call did not complete: the turn was ended to deliver the message that follows. Nothing refused it; re-run it if still needed.]",
    "[Tool call interrupted: the session ended before this call's result was recorded, so its outcome is unknown. Check whether it took effect before relying on it or running it again.]",
    "[Tool call skipped: the turn was stopped before this call ran, by the check whose denial is on another call in this batch. Nothing refused this call and it had no effects; re-run it if still needed.]",
    "[Tool call skipped: the turn ended to deliver the message that follows before this call ran. Nothing refused it; re-run it if still needed.]",
];

pub fn is_interruption_marker(text: &str) -> bool {
    INTERRUPTION_MARKERS
        .iter()
        .any(|marker| text.starts_with(marker))
}

fn tool_result_status(is_error: bool, output: &str) -> ItemStatus {
    match is_error {
        true if is_interruption_marker(output) => ItemStatus::Interrupted,
        true => ItemStatus::Failed,
        false => ItemStatus::Completed,
    }
}

fn user_message(text: &str, attachments: &[Attachment]) -> Value {
    let (text, taken) = crate::fold_attachments(text, attachments, |attachment| {
        matches!(
            attachment.kind(),
            AttachmentKind::Image | AttachmentKind::Pdf
        ) || attachment.kind() == AttachmentKind::Text && attachment.text().is_some()
    });
    let mut content = vec![json!({ "type": "text", "text": text })];
    for attachment in taken {
        content.push(match attachment.kind() {
            AttachmentKind::Image => json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": attachment.media_type,
                    "data": attachment.data_base64,
                }
            }),
            AttachmentKind::Pdf => {
                let mut block = json!({
                    "type": "document",
                    "source": {
                        "type": "base64",
                        "media_type": attachment.media_type,
                        "data": attachment.data_base64,
                    }
                });
                if let Some(name) = attachment.file_name() {
                    block["title"] = json!(name);
                }
                block
            }
            _ => {
                let mut block = json!({
                    "type": "document",
                    "source": {
                        "type": "text",
                        "media_type": "text/plain",
                        "data": attachment.text().unwrap_or_default(),
                    }
                });
                if let Some(name) = attachment.file_name() {
                    block["title"] = json!(name);
                }
                block
            }
        });
    }
    json!({
        "type": "user",
        "session_id": "",
        "parent_tool_use_id": null,
        "message": {
            "role": "user",
            "content": content,
        }
    })
}

pub(crate) enum ToolItem {
    Command {
        command: String,
        stage: CommandStage,
    },
    File {
        changes: Vec<FileChange>,
    },
    Tool {
        name: String,
        input: Value,
    },
    Plan {
        markdown: String,
    },
    PlanModeEntered {
        input: Value,
    },
    Subagent {
        agent_type: String,
        description: String,
        status: ItemStatus,
        summary: Option<String>,
        model: Option<String>,
        effort: Option<String>,
        in_run: Option<crate::RunPlace>,
        parent_item_id: Option<String>,
    },
}

pub(crate) enum CommandStage {
    Called,
    EndedBeforeResult(ItemStatus),
    Backgrounded { output: String },
}

impl ToolItem {
    pub(crate) fn started(name: String, input: Value) -> (Self, ItemContent) {
        if name == EXIT_PLAN_MODE {
            let markdown = plan_markdown(&input);
            (
                ToolItem::Plan {
                    markdown: markdown.clone(),
                },
                ItemContent::Plan { markdown },
            )
        } else if name == ENTER_PLAN_MODE {
            (
                ToolItem::PlanModeEntered { input },
                ItemContent::PlanModeEntered { reason: None },
            )
        } else if is_command_tool(&name) {
            let command = input.str_at("command").unwrap_or("").to_string();
            (
                ToolItem::Command {
                    command: command.clone(),
                    stage: CommandStage::Called,
                },
                ItemContent::CommandExecution {
                    command,
                    input: Vec::new(),
                    output: String::new(),
                    exit_code: None,
                    status: ItemStatus::InProgress,
                },
            )
        } else if is_file_tool(&name) {
            let changes = file_changes(&name, &input);
            (
                ToolItem::File {
                    changes: changes.clone(),
                },
                ItemContent::FileChange {
                    changes,
                    status: ItemStatus::InProgress,
                    output: None,
                    command: None,
                },
            )
        } else {
            let family = tool_family(&name, &input, None).0;
            (
                ToolItem::Tool {
                    name: name.clone(),
                    input: input.clone(),
                },
                ItemContent::ToolCall {
                    image_reads: Vec::new(),
                    name,
                    input,
                    output: None,
                    status: ItemStatus::InProgress,
                    family: family.map(Box::new),
                    workflow: None,
                },
            )
        }
    }

    pub(crate) fn finished(self, block: &Value, tool_use_result: Option<&Value>) -> ItemContent {
        let is_error = block.bool_at("is_error").unwrap_or(false);
        let ToolOutput { text, images } =
            ToolOutput::from_content(block.get("content").unwrap_or(&Value::Null));
        let status = tool_result_status(is_error, &text);
        match self {
            ToolItem::Command { command, .. } => {
                let (output, exit_code) = match is_error.then(|| exited(&text)).flatten() {
                    Some((code, rest)) => (rest.to_owned(), Some(code)),
                    None => (text, None),
                };
                ItemContent::CommandExecution {
                    command,
                    input: Vec::new(),
                    output,
                    exit_code,
                    status,
                }
            }
            ToolItem::File { mut changes } => {
                if let Some(structured_patch) =
                    tool_use_result.and_then(|result| result.get("structuredPatch"))
                {
                    let diff = render_structured_patch(structured_patch);
                    let path = tool_use_result
                        .and_then(|result| result.get("filePath"))
                        .and_then(Value::as_str);
                    for change in &mut changes {
                        if let Some(path) = path {
                            change.path = path.to_owned();
                        }
                        if let Some(diff) = &diff {
                            change.diff = Some(diff.clone());
                        }
                    }
                }
                ItemContent::FileChange {
                    changes,
                    status,
                    output: (!text.is_empty()).then_some(text),
                    command: None,
                }
            }
            ToolItem::Tool { name, input } => {
                let (family, output) = tool_family(&name, &input, Some((text, tool_use_result)));
                ItemContent::ToolCall {
                    image_reads: images,
                    name,
                    input,
                    output,
                    status,
                    family: family.map(Box::new),
                    workflow: None,
                }
            }
            ToolItem::Plan { markdown } => ItemContent::Plan { markdown },
            ToolItem::PlanModeEntered { input } => {
                if is_error {
                    ItemContent::ToolCall {
                        image_reads: images,
                        name: ENTER_PLAN_MODE.to_owned(),
                        input,
                        output: (!text.is_empty()).then_some(text),
                        status,
                        family: None,
                        workflow: None,
                    }
                } else {
                    ItemContent::PlanModeEntered { reason: None }
                }
            }
            ToolItem::Subagent {
                agent_type,
                description,
                summary,
                model,
                effort,
                in_run,
                ..
            } => ItemContent::Subagent {
                agent_type,
                description,
                status,
                summary,
                model,
                effort,
                in_run,
            },
        }
    }

    fn subagent(content: &ItemContent, parent_item_id: Option<String>) -> Option<Self> {
        let ItemContent::Subagent {
            agent_type,
            description,
            status,
            summary,
            model,
            effort,
            in_run,
        } = content
        else {
            return None;
        };
        Some(ToolItem::Subagent {
            agent_type: agent_type.clone(),
            description: description.clone(),
            status: *status,
            summary: summary.clone(),
            model: model.clone(),
            effort: effort.clone(),
            in_run: in_run.clone(),
            parent_item_id,
        })
    }

    fn subagent_content(&self) -> Option<ItemContent> {
        let ToolItem::Subagent {
            agent_type,
            description,
            status,
            summary,
            model,
            effort,
            in_run,
            parent_item_id: _,
        } = self
        else {
            return None;
        };
        Some(ItemContent::Subagent {
            agent_type: agent_type.clone(),
            description: description.clone(),
            status: *status,
            summary: summary.clone(),
            model: model.clone(),
            effort: effort.clone(),
            in_run: in_run.clone(),
        })
    }
}

pub struct TranscriptCall(ToolItem);

impl TranscriptCall {
    pub fn start(name: String, input: Value) -> (Self, ItemContent) {
        let (item, content) = ToolItem::started(name, input);
        (Self(item), content)
    }

    pub fn finish(self, block: &Value, tool_use_result: Option<&Value>) -> ItemContent {
        self.0.finished(block, tool_use_result)
    }
}

enum TailRequest {
    Start {
        parent_id: String,
        task_id: String,
        session_id: String,
    },
    Follow {
        parent_id: String,
        task_id: String,
        session_id: String,
    },
    PreferPath {
        parent_id: String,
        path: PathBuf,
    },
    Drain {
        parent_id: String,
    },
    Stop {
        parent_id: String,
    },
}

struct PendingApproval {
    input: Value,
    suggestions: HashMap<String, Value>,
}

enum ChildItemStage {
    Started,
    Updated(Box<ItemContent>),
    Completed,
}

struct PendingBackgroundMove {
    item_id: String,
    task_announced: bool,
}

struct PendingRewind {
    checkpoint_id: String,
    mode: RewindMode,
    last_message: Option<String>,
    step: RewindStep,
    files: Option<RewindFiles>,
    files_failure: Option<RewindFailure>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RewindStep {
    Interrupt,
    Files,
    Conversation,
    Preview,
}

#[derive(Default)]
struct AssistantMessageState {
    blocks_seen: usize,
    model: Option<String>,
}

#[derive(Default)]
pub(crate) struct Mapper {
    prompt_suggestions: bool,
    session_id: Option<String>,
    current_message_id: Option<String>,
    assistant_messages: HashMap<String, AssistantMessageState>,
    turn_counter: usize,
    current_turn_id: Option<String>,
    awaiting_turn_checkpoint: bool,
    control_counter: usize,
    tool_items: HashMap<String, ToolItem>,
    task_tools: HashMap<String, String>,
    child_mappers: HashMap<String, crate::subagent_tail::TranscriptMapper>,
    workflow_runs: HashMap<String, workflow::WorkflowRun>,
    tail_requests: Vec<TailRequest>,
    tailed: HashSet<String>,
    pending_subagent_terminals: HashMap<String, AgentEvent>,
    child_items: HashMap<String, ChildItemStage>,
    pending_approvals: HashMap<String, PendingApproval>,
    pending_user_input: HashMap<String, PendingUserInput>,
    interrupt_pending: bool,
    applied_permission_mode: String,
    auto_unavailable: Option<String>,
    pending_permission_modes: HashMap<String, String>,
    pending_background_moves: HashMap<String, PendingBackgroundMove>,
    deferred_background_moves: HashSet<String>,
    pending_usage_reads: HashMap<String, smol::channel::Sender<Result<Value, String>>>,
    pending_task_outputs: HashMap<String, tasks::OutputReader>,
    pending_side_questions:
        HashMap<String, smol::channel::Sender<Result<crate::SideAnswer, String>>>,
    pending_initialize: Option<String>,
    pending_worktrees: HashMap<String, WorktreeRequest>,
    subagent_worktrees: HashMap<String, (PathBuf, PathBuf)>,
    launch_cwd: Option<PathBuf>,
    cwd: Option<PathBuf>,
    worktrees: Vec<PathBuf>,
    before_worktree: Option<PathBuf>,
    outgoing: Vec<Value>,
    request_usage: Value,
    latest_usage: TokenUsage,
    usage_message_id: Option<String>,
    usage_message_ids: HashSet<String>,
    result_ids: HashSet<String>,
    pending_steers: VecDeque<String>,
    stopping: bool,
    saw_requesting: bool,
    background_tasks: Vec<crate::BackgroundTask>,
    background_drain_withheld: bool,
    applied_settings: ClaudeLaunchOptions,
    pending_settings: Option<PendingSettings>,
    pending_settings_read: Option<String>,
    pending_window_read: Option<String>,
    compact_window: Option<u64>,
    skills: Vec<String>,
    reported_model: Option<String>,
    reported_fast_mode: Option<bool>,
    pending_rewinds: HashMap<String, PendingRewind>,
    rewind_previews: HashMap<String, RewindFiles>,
    steer_uuids: HashMap<String, String>,
    last_served_model: Option<String>,
    limit_resets_at: Option<u64>,
    warned_stop_reason: Option<String>,
    pending_edit_diff: Option<String>,
    continuation: Option<Continuation>,
    continuation_prompt: Option<String>,
    woken_on_schedule: bool,
    denied_calls: HashSet<String>,
    failed_mcp_servers: HashSet<String>,
    pending_mcp_status: Option<(String, Vec<String>)>,
    warned_limits: HashSet<(String, u64, u64)>,
}

impl Mapper {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::new_configured("default".to_owned())
    }

    fn new_configured(applied_permission_mode: String) -> Self {
        Self {
            applied_permission_mode,
            request_usage: json!({}),
            ..Self::default()
        }
    }

    fn take_outgoing(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.outgoing)
    }

    fn take_tail_requests(&mut self) -> Vec<TailRequest> {
        std::mem::take(&mut self.tail_requests)
    }

    fn frame_session_id(&self, msg: &Value) -> String {
        msg.non_empty_str("session_id")
            .or(self.session_id.as_deref())
            .unwrap_or_default()
            .to_owned()
    }

    async fn on_wire_message(&mut self, msg: Value, claude_dir: Option<&Path>) -> Vec<AgentEvent> {
        let resumed = msg.str_ptr("/tool_use_result/resumedAgentId");
        let task_id = resumed.or_else(|| {
            (msg.str_at("type") == Some("system"))
                .then(|| msg.str_at("task_id"))
                .flatten()
        });
        let session_id = self.frame_session_id(&msg);
        if let Some(task_id) = task_id
            && !self.names_workflow_run(&msg)
            && self.task_tools.get(task_id).is_none_or(|id| {
                !matches!(self.tool_items.get(id), Some(ToolItem::Subagent { .. }))
            })
            && let Some(root) = claude_dir
            && !session_id.is_empty()
        {
            let root = root.to_owned();
            let session = session_id.clone();
            let task = task_id.to_owned();
            if let Some(item) = crate::process::unblock(move || {
                crate::subagent_tail::read_subagent_spawn(&root, &session, &task)
            })
            .await
            {
                self.task_tools.insert(task_id.to_owned(), item.id.clone());
                if let Some(tool) = ToolItem::subagent(&item.content, item.parent_item_id) {
                    self.tool_items.entry(item.id).or_insert(tool);
                }
            }
        }
        let resumed = resumed.and_then(|task_id| self.task_tools.get(task_id).cloned());
        let mut events = self.on_message(msg);
        if let Some(parent_id) = resumed {
            events.extend(self.update_subagent(&parent_id, ItemStatus::InProgress, None));
        }
        events
    }

    pub(crate) fn on_message(&mut self, msg: Value) -> Vec<AgentEvent> {
        if let Some(parent_id) = msg.str_at("parent_tool_use_id").filter(|id| !id.is_empty()) {
            let mut events = match crate::subagent_tail::model_and_effort(&msg) {
                Some((model, effort)) => self.note_subagent_model(parent_id, model, effort),
                None => Vec::new(),
            };
            let child = self
                .child_mappers
                .entry(parent_id.to_owned())
                .or_insert_with(|| crate::subagent_tail::TranscriptMapper::new(parent_id))
                .map_value(&msg);
            events.extend(self.fold_child_events(child));
            return events;
        }
        let mut events = self.on_continuation(&msg);
        events.extend(match msg.str_at("type") {
            Some("system") => self.on_system(&msg),
            Some("stream_event") => {
                let mut events = self.synthesized_turn_started();
                events.extend(self.on_stream_event(&msg));
                events
            }
            Some("assistant") => {
                let mut events = self.synthesized_turn_started();
                let steer_events = if self.saw_requesting {
                    Vec::new()
                } else {
                    self.accept_pending_steers()
                };
                events.extend(steer_events);
                events.extend(self.on_assistant(&msg));
                events
            }
            Some("user") => self.on_user(&msg),
            Some("control_request") => self.on_control_request(&msg),
            Some("control_cancel_request") => self.on_control_cancel_request(&msg),
            Some("control_response") => self.on_control_response(&msg),
            Some("rate_limit_event") => self.on_rate_limit_event(&msg),
            Some("result") => self.on_result(&msg),
            Some("prompt_suggestion") => msg
                .str_at("suggestion")
                .map(|suggestion| AgentEvent::PromptSuggested {
                    suggestion: suggestion.to_owned(),
                })
                .into_iter()
                .collect(),
            Some("conversation_reset") => self.on_conversation_reset(),
            Some("command_lifecycle") => {
                if msg.str_at("state") == Some("started") {
                    self.woken_on_schedule = msg.str_at("wakeup_source").is_some();
                }
                Vec::new()
            }
            other => {
                log::debug!("claude: ignoring message type {other:?}");
                Vec::new()
            }
        });
        events
    }

    fn on_continuation(&mut self, msg: &Value) -> Vec<AgentEvent> {
        if self.continuation.is_none() {
            return Vec::new();
        }
        match msg.str_at("type") {
            Some("user") => {
                if let Some(text) = prompt_text(msg) {
                    self.continuation_prompt = Some(text);
                }
                Vec::new()
            }
            Some("assistant" | "stream_event" | "result") if msg.get("resume_reason").is_some() => {
                self.continuation = None;
                let started = self.synthesized_turn_started();
                let text = self
                    .continuation_prompt
                    .take()
                    .unwrap_or_else(|| CONTINUATION_PROMPT.to_owned());
                let mut events = vec![AgentEvent::ItemCompleted(ThreadItem::new(
                    format!(
                        "claude-continuation-{}",
                        self.current_turn_id.as_deref().unwrap_or_default()
                    ),
                    ItemContent::user(text, Vec::new()),
                ))];
                events.extend(started);
                events
            }
            Some("system") if msg.str_at("subtype") == Some("session_state_changed") => {
                match msg.str_at("state") {
                    Some("running") => {
                        self.continuation = Some(Continuation::Running);
                        Vec::new()
                    }
                    Some("idle") => {
                        self.continuation = None;
                        vec![AgentEvent::ContinuationDeclined]
                    }
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    fn permission_options(&self) -> AgentEvent {
        let mut descriptor =
            crate::permission_control(ProviderKind::ClaudeCode).expect("Claude permission control");
        if let OptionDescriptor::Select { options, .. } = &mut descriptor {
            if let Some(auto) = options.iter_mut().find(|option| option.value == "auto") {
                auto.unavailable.clone_from(&self.auto_unavailable);
            }
            if !options
                .iter()
                .any(|option| option.value == self.applied_permission_mode)
            {
                options.push(crate::SelectOption {
                    unavailable: Some(if self.applied_permission_mode == "plan" {
                        "Entered by the agent".into()
                    } else {
                        "Reported by Claude".into()
                    }),
                    ..crate::SelectOption::new(
                        self.applied_permission_mode.clone(),
                        self.applied_permission_mode.clone(),
                    )
                });
            }
        }
        AgentEvent::ProviderOptions {
            descriptors: vec![descriptor],
            selections: vec![OptionSelection {
                id: "permissionMode".into(),
                value: json!(self.applied_permission_mode),
            }],
        }
    }

    fn on_rate_limit_event(&mut self, msg: &Value) -> Vec<AgentEvent> {
        let info = msg.get("rate_limit_info");
        self.limit_resets_at = info
            .filter(|info| info.str_at("status") == Some("rejected"))
            .and_then(|info| info.get("resetsAt"))
            .and_then(Value::as_u64);
        info.and_then(|info| self.limit_warning(info))
            .into_iter()
            .collect()
    }

    fn limit_warning(&mut self, info: &Value) -> Option<AgentEvent> {
        if info.str_at("status") != Some("allowed_warning") {
            return None;
        }
        let limit = info.str_at("rateLimitType")?;
        let resets_at = info.u64_at("resetsAt")?;
        let passed = info
            .f64_at("surpassedThreshold")
            .or_else(|| info.f64_at("utilization"))?;
        if !self
            .warned_limits
            .insert((limit.to_owned(), resets_at, percent(passed)))
        {
            return None;
        }
        let used = percent(info.f64_at("utilization").unwrap_or(passed));
        let left = resets_at.saturating_sub(crate::now_unix_millis() / 1000);
        Some(AgentEvent::Warning {
            message: limit_message(limit, used, left),
        })
    }

    fn on_conversation_reset(&mut self) -> Vec<AgentEvent> {
        self.forget_context_use();
        vec![
            AgentEvent::CheckpointsCleared,
            AgentEvent::ContextCompacted(crate::Compaction {
                trigger: Some("clear".into()),
                ..Default::default()
            }),
        ]
    }

    fn forget_context_use(&mut self) {
        self.request_usage = json!({});
        self.usage_message_id = None;
        self.current_message_id = None;
        self.latest_usage.used_tokens = None;
        self.latest_usage.prompt_tokens = None;
        self.latest_usage.input_tokens = None;
        self.latest_usage.cached_input_tokens = None;
        self.latest_usage.output_tokens = None;
        self.latest_usage.freshness = crate::ContextFreshness::AwaitingObservation;
    }

    fn synthesized_turn_started(&mut self) -> Vec<AgentEvent> {
        if self.session_id.is_some() && self.current_turn_id.is_none() {
            let turn_id = self.start_turn();
            self.awaiting_turn_checkpoint = false;
            vec![AgentEvent::TurnStarted { turn_id }]
        } else {
            Vec::new()
        }
    }

    fn on_system(&mut self, msg: &Value) -> Vec<AgentEvent> {
        if msg.str_at("subtype") == Some("status") && msg.str_at("status") == Some("requesting") {
            self.saw_requesting = true;
            return self.accept_pending_steers();
        }
        match msg.str_at("subtype") {
            Some("init") => {}
            Some("compact_boundary") => {
                self.forget_context_use();
                return vec![AgentEvent::ContextCompacted(crate::Compaction {
                    in_progress: false,
                    trigger: msg.str_ptr_owned("/compact_metadata/trigger"),
                    pre_tokens: msg.u64_ptr("/compact_metadata/pre_tokens"),
                    post_tokens: msg.u64_ptr("/compact_metadata/post_tokens"),
                    dropped_tokens: msg.u64_ptr("/compact_metadata/cumulative_dropped_tokens"),
                    duration_ms: msg.u64_ptr("/compact_metadata/duration_ms"),
                })];
            }
            Some("status") if msg.str_at("status") == Some("compacting") => {
                self.latest_usage.freshness = crate::ContextFreshness::Compacting;
                return vec![AgentEvent::ContextCompacted(crate::Compaction {
                    in_progress: true,
                    trigger: None,
                    pre_tokens: None,
                    ..Default::default()
                })];
            }
            Some("task_started") => return self.on_task_started(msg),
            Some("task_progress") => return self.on_task_progress(msg),
            Some("task_updated") => return self.on_task_updated(msg),
            Some("task_notification") => return self.on_task_notification(msg),
            Some("background_tasks_changed") => return self.on_background_tasks_changed(msg),
            Some("session_state_changed")
                if msg.str_at("state") == Some("idle") && self.background_drain_withheld =>
            {
                self.background_drain_withheld = false;
                return vec![AgentEvent::BackgroundTasksChanged { count: 0 }];
            }
            Some("status") => {
                let Some(mode) = msg.str_at("permissionMode") else {
                    log::debug!("claude: ignoring system/status {:?}", msg.get("status"));
                    return Vec::new();
                };
                if mode == "auto" {
                    self.auto_unavailable = None;
                }
                self.applied_permission_mode = mode.to_owned();
                return vec![self.permission_options()];
            }
            Some("model_refusal_fallback" | "model_fallback" | "model_consent_fallback") => {
                return self.on_model_fallback(msg);
            }
            Some("api_retry") => return vec![api_retry_notice(msg)],
            Some("informational") => return notice(msg.get("content")),
            Some("notification") => return notice(msg.get("text")),
            Some("hook_response") => return hook_item(msg).into_iter().collect(),
            Some("memory_recall") => return vec![recalled_memories(msg)],
            Some("permission_denied") => {
                self.denied_calls
                    .extend(msg.str_at("tool_use_id").map(str::to_owned));
                return Vec::new();
            }
            Some("session_writes_lost") => return vec![writes_lost_notice(msg)],
            Some("commands_changed") => return self.on_commands_changed(msg),
            other => {
                log::debug!("claude: ignoring system/{other:?}");
                return Vec::new();
            }
        }
        if let Some(mode) = msg.str_at("permissionMode") {
            if mode == "auto" {
                self.auto_unavailable = None;
            } else if self.session_id.is_none() && self.applied_permission_mode == "auto" {
                self.auto_unavailable =
                    Some("Not available: the session started in another mode".into());
            }
            self.applied_permission_mode = mode.to_owned();
        }
        let moved = msg
            .str_at("cwd")
            .filter(|cwd| {
                self.worktrees
                    .iter()
                    .any(|worktree| crate::same_directory(worktree, Path::new(cwd)))
            })
            .and_then(|cwd| self.move_session(PathBuf::from(cwd)));
        let fast_mode = self.observe_fast_mode(msg.get("fast_mode_state"));
        self.observe_mcp_servers(msg.arr_slice("mcp_servers"));
        if self.session_id.is_some() && self.session_id.as_deref() == msg.str_at("session_id") {
            let mut events = vec![self.permission_options()];
            events.extend(
                msg.str_at("model")
                    .and_then(|model| self.observe_model(model)),
            );
            events.extend(fast_mode);
            events.extend(moved);
            return events;
        }
        let session_id = match msg.str_at("session_id") {
            Some(id) => id.to_string(),
            None => return fast_mode.into_iter().collect(),
        };
        self.session_id = Some(session_id.clone());
        let model = msg.str_at("model").map(|model| self.tcode_model(model));
        self.reported_model.clone_from(&model);
        let mut events = vec![
            AgentEvent::SessionStarted {
                provider_session_id: session_id.clone(),
                resume: ResumeCursor(json!({ "session_id": session_id })),
                model,
            },
            self.permission_options(),
            AgentEvent::RewindAvailability { unavailable: None },
        ];
        events.extend(fast_mode);
        let commands = parse_provider_commands(msg);
        self.skills = commands
            .iter()
            .filter(|command| command.kind == ProviderCommandKind::Skill)
            .map(|command| command.name.clone())
            .collect();
        if !commands.is_empty() {
            events.push(AgentEvent::ProviderCommands { commands });
        }
        events.extend(moved);
        events
    }

    fn on_model_fallback(&mut self, msg: &Value) -> Vec<AgentEvent> {
        let Some(actual) = msg.str_at("fallback_model") else {
            log::debug!("claude: ignoring a model fallback that names no model");
            return Vec::new();
        };
        let mut events =
            self.observe_served_model(&json!({ "model": actual }), msg.get("original_model"));
        let said = msg.str_at("content").filter(|said| !said.trim().is_empty());
        for event in &mut events {
            if let AgentEvent::ServedModel { reason, .. } = event {
                *reason = said.map(str::to_owned);
            }
        }
        events
    }

    fn on_commands_changed(&mut self, msg: &Value) -> Vec<AgentEvent> {
        let Some(pushed) = msg.array_at("commands") else {
            log::debug!("claude: ignoring commands_changed without a command list");
            return Vec::new();
        };
        vec![AgentEvent::ProviderCommands {
            commands: pushed_provider_commands(pushed, &self.skills),
        }]
    }

    fn accept_pending_steers(&mut self) -> Vec<AgentEvent> {
        if self.stopping {
            return Vec::new();
        }
        self.pending_steers
            .drain(..)
            .map(|request_id| AgentEvent::SteerAccepted { request_id })
            .collect()
    }

    fn on_result(&mut self, msg: &Value) -> Vec<AgentEvent> {
        if let Some(id) = msg.str_at("uuid")
            && !self.result_ids.insert(id.to_owned())
        {
            return Vec::new();
        }
        if self.current_turn_id.is_some()
            && msg.str_ptr("/origin/kind") == Some("task-notification")
            && msg.u64_at("num_turns") == Some(0)
        {
            self.background_drain_withheld = false;
            return vec![AgentEvent::BackgroundTasksChanged {
                count: self.background_tasks.len(),
            }];
        }
        self.awaiting_turn_checkpoint = false;
        let mut events = self.observe_stop_reason(msg.str_at("stop_reason"));
        events.extend(self.observe_fast_mode(msg.get("fast_mode_state")));
        let turn_id = self
            .current_turn_id
            .take()
            .unwrap_or_else(|| format!("turn-{}", self.turn_counter.max(1)));
        let answered = !self.assistant_messages.is_empty();
        self.assistant_messages.clear();
        let mut status = result_status(msg);
        if std::mem::take(&mut self.interrupt_pending)
            && (status != TurnStatus::Completed || !answered)
        {
            status = TurnStatus::Interrupted;
        }
        let usage = msg.get("usage").map(|u| {
            let aggregate = map_usage(u, msg.get("modelUsage"));
            let processed = [
                "input_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
                "output_tokens",
            ]
            .into_iter()
            .any(|key| u.get(key).and_then(Value::as_u64).is_some())
            .then(|| crate::processed_tokens(aggregate));
            let mut usage = self.latest_usage;
            usage.context_window = self
                .last_served_model
                .as_deref()
                .and_then(|model| {
                    msg.get("modelUsage")?
                        .as_object()?
                        .iter()
                        .find(|(key, value)| {
                            key.split('[').next() == Some(model)
                                || value.str_at("canonicalModel") == Some(model)
                        })?
                        .1
                        .get("contextWindow")?
                        .as_u64()
                })
                .or_else(|| {
                    msg.get("modelUsage")?
                        .as_object()
                        .filter(|m| m.len() == 1)?
                        .values()
                        .next()?
                        .get("contextWindow")?
                        .as_u64()
                })
                .or(usage.context_window);
            usage.context_window = match (self.compact_window, usage.context_window) {
                (Some(compact), Some(model)) => Some(compact.min(model)),
                (compact, model) => compact.or(model),
            };
            usage.turn_processed_tokens = processed;
            usage.total_processed_tokens = None;
            usage.cost_usd = msg.f64_at("total_cost_usd");
            usage.duration_ms = msg.u64_at("duration_ms");
            self.latest_usage = usage;
            usage
        });
        if status == TurnStatus::Failed {
            let detail = msg
                .str_at("result")
                .filter(|text| !text.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| msg.to_string());
            let subtype = msg.str_at("subtype").unwrap_or("error");
            events.push(AgentEvent::Error {
                message: format!("claude turn failed ({subtype}): {detail}"),
                fatal: false,
            });
            if let Some(resets_at) = self.limit_resets_at.take() {
                events.push(AgentEvent::UsageLimitReached { resets_at });
            }
        }
        self.limit_resets_at = None;
        self.background_drain_withheld = false;
        events.push(AgentEvent::BackgroundTasksChanged {
            count: self.background_tasks.len(),
        });
        events.push(AgentEvent::TurnCompleted {
            turn_id,
            status,
            usage,
        });
        let read = self.window_read_request();
        self.outgoing.push(read);
        events
    }
}

fn prompt_text(msg: &Value) -> Option<String> {
    let text = match msg.pointer("/message/content")? {
        Value::String(text) => text.clone(),
        Value::Array(blocks)
            if blocks
                .iter()
                .all(|block| block.str_at("type") == Some("text")) =>
        {
            blocks
                .iter()
                .filter_map(|block| block.str_at("text"))
                .collect::<Vec<_>>()
                .join("\n")
        }
        _ => return None,
    };
    (!text.trim().is_empty()).then_some(text)
}

fn notice(text: Option<&Value>) -> Vec<AgentEvent> {
    text.and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(|text| AgentEvent::Warning {
            message: text.to_owned(),
        })
        .into_iter()
        .collect()
}

fn percent(share: f64) -> u64 {
    (share * 100.0).round() as u64
}

fn limit_message(limit: &str, used: u64, seconds_left: u64) -> String {
    let limit = match limit {
        "five_hour" => "5-hour limit",
        "seven_day" => "weekly limit",
        "seven_day_opus" => "weekly Opus limit",
        "seven_day_sonnet" => "weekly Sonnet limit",
        "overage" => "extra usage limit",
        other => other,
    };
    let minutes = seconds_left.div_ceil(60);
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    let left = match (days, hours) {
        (0, 0) => format!("{minutes}m"),
        (0, _) => format!("{hours}h {minutes}m"),
        _ => format!("{days}d {hours}h"),
    };
    format!("{used}% of the {limit} is used. It resets in {left}.")
}

fn hook_item(msg: &Value) -> Option<AgentEvent> {
    let failed = msg.str_at("outcome") == Some("error");
    let output = msg.str_at("output").unwrap_or_default().trim();
    let event = msg.str_at("hook_event").unwrap_or_default();
    let reaches_model = match serde_json::from_str::<Value>(output) {
        Ok(Value::Object(answer)) => {
            let answer = Value::Object(answer);
            [
                "/systemMessage",
                "/reason",
                "/stopReason",
                "/hookSpecificOutput/additionalContext",
                "/hookSpecificOutput/permissionDecisionReason",
            ]
            .iter()
            .any(|said| answer.pointer(said).is_some())
        }
        _ => {
            !output.is_empty()
                && matches!(
                    event,
                    "SessionStart" | "UserPromptSubmit" | "UserPromptExpansion"
                )
        }
    };
    if !failed && !reaches_model {
        return None;
    }
    let status = if failed {
        ItemStatus::Failed
    } else {
        ItemStatus::Completed
    };
    let output = match msg.get("exit_code").and_then(Value::as_i64) {
        Some(code) if failed && output.is_empty() => format!("exit code {code}"),
        _ => output.to_owned(),
    };
    Some(AgentEvent::ItemCompleted(ThreadItem::new(
        msg.str_at("hook_id")?,
        ItemContent::tool_call(
            format!("Hook {}", msg.str_at("hook_name").unwrap_or(event)),
            json!({}),
            Some(output),
            status,
        ),
    )))
}

fn recalled_memories(msg: &Value) -> AgentEvent {
    let memories = msg
        .arr_slice("memories")
        .iter()
        .map(
            |memory| match (memory.str_at("path"), memory.str_at("content")) {
                (Some(path), Some(content)) => format!("{path}\n{content}"),
                (path, content) => path.or(content).unwrap_or_default().to_owned(),
            },
        )
        .collect::<Vec<_>>()
        .join("\n\n");
    AgentEvent::ItemCompleted(ThreadItem::new(
        msg.str_at("uuid").unwrap_or("claude-memory-recall"),
        ItemContent::tool_call(
            "Recalled memory",
            json!({}),
            Some(memories),
            ItemStatus::Completed,
        ),
    ))
}

fn writes_lost_notice(msg: &Value) -> AgentEvent {
    let lost = msg
        .array_at("lost")
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|what| match what {
            "transcript" => "lines of the session transcript",
            "global_config" => "changes to ~/.claude.json",
            other => other,
        })
        .collect::<Vec<_>>()
        .join(" and ");
    let code = msg
        .str_at("error_code")
        .map(|code| format!(" ({code})"))
        .unwrap_or_default();
    AgentEvent::Warning {
        message: format!(
            "claude could not save {lost}: the disk is full or over its quota{code}. \
             A session resumed from here may miss part of the conversation."
        ),
    }
}

fn api_retry_notice(msg: &Value) -> AgentEvent {
    let count = |key| msg.get(key).and_then(Value::as_u64);
    let mut cause = msg.str_at("error").unwrap_or("unknown").to_owned();
    if let Some(status) = count("error_status") {
        cause.push_str(&format!(", HTTP {status}"));
    }
    if let Some(waited) = msg.u64_ptr("/no_response/waited_ms") {
        cause.push_str(&format!(", no response in {}s", waited / 1000));
    }
    let attempt = count("attempt").map_or("?".into(), |n| n.to_string());
    let max = count("max_retries").map_or("?".into(), |n| n.to_string());
    let delay =
        count("retry_delay_ms").map_or("?".into(), |ms| format!("{:.1}s", ms as f64 / 1000.0));
    AgentEvent::RequestRetry {
        message: format!("claude API request failed ({cause}); retry {attempt}/{max} in {delay}"),
    }
}

fn tool_family(
    name: &str,
    input: &Value,
    result: Option<(String, Option<&Value>)>,
) -> (Option<ToolFamily>, Option<String>) {
    let text = |key: &str| input.get(key).and_then(Value::as_str);
    let (output, structured) = match result {
        Some((text, structured)) => (Some(text), structured.filter(|value| value.is_object())),
        None => (None, None),
    };
    let family = match name {
        "Read" => {
            let Some(path) = text("file_path") else {
                return (None, output);
            };
            let file = structured
                .filter(|result| result.str_at("type") == Some("text"))
                .and_then(|result| result.get("file"));
            if let Some(file) = file
                && let Some(content) = file.str_at("content")
            {
                let first_line = file.u64_at("startLine");
                if content.is_empty() {
                    return (
                        Some(ToolFamily::Read {
                            path: path.to_owned(),
                            first_line,
                            note: output.filter(|text| !text.trim().is_empty()),
                        }),
                        Some(String::new()),
                    );
                }
                if let Some(first_line) = first_line
                    && output.as_deref().and_then(numbered_read)
                        == Some((first_line, content.to_owned()))
                {
                    return (
                        Some(ToolFamily::Read {
                            path: path.to_owned(),
                            first_line: Some(first_line),
                            note: None,
                        }),
                        Some(content.to_owned()),
                    );
                }
            }
            if structured.is_none()
                && let Some((first_line, content)) = output.as_deref().and_then(numbered_read)
            {
                return (
                    Some(ToolFamily::Read {
                        path: path.to_owned(),
                        first_line: Some(first_line),
                        note: None,
                    }),
                    Some(content),
                );
            }
            ToolFamily::Read {
                path: path.to_owned(),
                first_line: None,
                note: None,
            }
        }
        "Grep" => {
            let path = text("path").map(str::to_owned);
            let hits = structured.and_then(|result| {
                match text("output_mode").unwrap_or("files_with_matches") {
                    "files_with_matches" => filenames(result),
                    "content" => result
                        .str_at("content")
                        .map(|content| grep_lines(content, path.as_deref())),
                    _ => None,
                }
            });
            ToolFamily::Search {
                scope: SearchScope::Content,
                pattern: text("pattern").map(str::to_owned),
                path,
                glob: text("glob").map(str::to_owned),
                hits,
            }
        }
        "Glob" => ToolFamily::Search {
            scope: SearchScope::Files,
            pattern: text("pattern").map(str::to_owned),
            path: text("path").map(str::to_owned),
            glob: None,
            hits: structured.and_then(filenames),
        },
        "WebFetch" => {
            let Some(url) = text("url") else {
                return (None, output);
            };
            ToolFamily::Fetch {
                url: url.to_owned(),
                prompt: text("prompt").map(str::to_owned),
            }
        }
        "WebSearch" => {
            let Some(query) = text("query") else {
                return (None, output);
            };
            ToolFamily::WebSearch {
                query: query.to_owned(),
                links: structured
                    .and_then(|result| result.get("results"))
                    .and_then(Value::as_array)
                    .map(|results| {
                        results
                            .iter()
                            .filter_map(|result| result.get("content")?.as_array())
                            .flatten()
                            .filter_map(|link| {
                                Some(WebLink {
                                    title: link.str_at("title").unwrap_or_default().to_owned(),
                                    url: link.get("url")?.as_str()?.to_owned(),
                                })
                            })
                            .collect()
                    }),
            }
        }
        "ToolSearch" => {
            let Some(query) = text("query") else {
                return (None, output);
            };
            ToolFamily::LoadTools {
                query: query.to_owned(),
                tools: structured
                    .and_then(|result| result.get("matches"))
                    .and_then(Value::as_array)
                    .map(|matches| {
                        matches
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    }),
            }
        }
        "Skill" => match text("skill") {
            Some(name) => ToolFamily::Skill {
                name: name.to_owned(),
            },
            None => return (None, output),
        },
        "AskUserQuestion" => {
            let Some(asked) = input.array_at("questions") else {
                return (None, output);
            };
            let answers = structured.and_then(|result| result.get("answers"));
            ToolFamily::Question {
                questions: asked
                    .iter()
                    .filter_map(|question| {
                        let text = question.get("question")?.as_str()?;
                        let options = crate::tool_output::parse_user_input_options(question);
                        let answers = match answers.and_then(|answers| answers.get(text)) {
                            Some(Value::String(answer)) => chosen(answer, &options),
                            other @ Some(Value::Array(_)) => {
                                crate::tool_output::value_strings(other)
                            }
                            _ => Vec::new(),
                        };
                        Some(AskedQuestion {
                            question: text.to_owned(),
                            options,
                            answers,
                        })
                    })
                    .collect(),
            }
        }
        _ => return (None, output),
    };
    (Some(family), output)
}

fn chosen(answer: &str, options: &[UserInputOption]) -> Vec<String> {
    let mut picked = Vec::new();
    let mut rest = answer;
    while !rest.is_empty() {
        let next = options
            .iter()
            .flat_map(|option| {
                let quoted = serde_json::to_string(&option.label).unwrap_or_default();
                [option.label.len(), quoted.len()]
                    .into_iter()
                    .zip([option.label.clone(), quoted])
                    .map(move |(length, token)| (length, token, option.label.clone()))
            })
            .filter(|(length, token, _)| {
                rest.starts_with(token.as_str())
                    && (rest.len() == *length || rest[*length..].starts_with(", "))
            })
            .max_by_key(|(length, _, _)| *length);
        let Some((length, _, label)) = next else {
            picked.push(rest.to_owned());
            break;
        };
        picked.push(label);
        rest = rest[length..].strip_prefix(", ").unwrap_or_default();
    }
    picked
}

fn filenames(result: &Value) -> Option<Vec<SearchHit>> {
    let names = result.get("filenames")?.as_array()?;
    Some(
        names
            .iter()
            .filter_map(Value::as_str)
            .map(|path| SearchHit {
                path: path.to_owned(),
                line: None,
                text: None,
            })
            .collect(),
    )
}

fn grep_lines(content: &str, searched: Option<&str>) -> Vec<SearchHit> {
    fn numbered(text: &str) -> Option<(u64, &str)> {
        let (number, rest) = text.split_once(':')?;
        Some((number.parse().ok()?, rest))
    }
    content
        .lines()
        .filter_map(|line| {
            let (path, (number, text)) = match numbered(line) {
                Some(found) => (searched?, found),
                None => line
                    .match_indices(':')
                    .find_map(|(at, _)| Some((&line[..at], numbered(&line[at + 1..])?)))?,
            };
            Some(SearchHit {
                path: path.to_owned(),
                line: Some(number),
                text: Some(text.to_owned()),
            })
        })
        .collect()
}

fn numbered_read(text: &str) -> Option<(u64, String)> {
    let mut rows = text.split('\n');
    let (first, line) = rows.next()?.split_once('\t')?;
    let first: u64 = first.parse().ok()?;
    let mut lines = vec![line];
    for (row, number) in rows.zip(first + 1..) {
        lines.push(row.strip_prefix(&format!("{number}\t"))?);
    }
    Some((first, lines.join("\n")))
}

fn is_file_tool(name: &str) -> bool {
    matches!(name, "Write" | "Edit" | "NotebookEdit")
}

fn is_command_tool(name: &str) -> bool {
    matches!(name, "Bash" | "PowerShell")
}

fn exited(text: &str) -> Option<(i32, &str)> {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let code = first.strip_prefix("Exit code ")?.trim().parse().ok()?;
    Some((code, rest))
}

fn handback_summary(
    handback: Option<&Value>,
    report: Option<&Value>,
    text: Option<String>,
) -> Option<String> {
    if handback.is_none() {
        return text.filter(|text| !is_handback_note(text));
    }
    let report = report?;
    let text = report
        .str_at("text")
        .filter(|text| !text.trim().is_empty())?;
    Some(match report.str_at("warning") {
        Some(warning) => format!("{warning}\n\n{text}"),
        None => text.to_owned(),
    })
}

pub(crate) fn is_handback_note(text: &str) -> bool {
    let text = text.trim_start();
    [
        "This agent's report was delivered to you",
        "This agent has not reported yet",
        "The subagent ended without delivering a report",
    ]
    .iter()
    .any(|note| text.starts_with(note))
}

async fn claude_version(
    binary: Option<&Path>,
    launch_env: &LaunchEnv,
    processes: &crate::SessionProcesses,
) -> Option<(u32, u32, u32)> {
    let bin = crate::resolve_binary(binary, "claude")
        .unwrap_or_else(|_| std::path::PathBuf::from("claude"));
    crate::process::probe_version(&bin, launch_env, ProviderKind::ClaudeCode, processes).await
}

pub async fn list_models(
    binary_path: Option<PathBuf>,
    launch_env: LaunchEnv,
    refresh: CatalogRefresh,
    processes: &crate::SessionProcesses,
) -> Result<crate::ModelListing, AgentError> {
    crate::process::unblock(move || {
        crate::claude_manifest::refresh(refresh.cache_dir.as_deref(), refresh.proxy.as_deref())
    })
    .await;
    let version = claude_version(binary_path.as_deref(), &launch_env, processes).await;
    Ok(crate::ModelListing {
        models: crate::claude_manifest::current().models_for_version(version),
        problems: crate::claude_manifest::problems(),
        account_usage: None,
    })
}

mod control;
mod parse;
mod requests;
mod stream;
mod tasks;
mod workflow;
pub use parse::*;

#[cfg(test)]
mod tests;

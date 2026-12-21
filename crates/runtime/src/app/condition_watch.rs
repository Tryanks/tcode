use std::path::PathBuf;

use super::active_session::{Envelope, QueuedMessageKind};
use super::control::Caller;
use super::*;
use control_mcp::{CancelConditionWatchParams, WatchConditionParams};
use tcode_core::condition_watch::{
    self as watch, CheckEvaluation, CommandOutput, ConditionMatcher, ConditionWatch,
    ConditionWatchMode, ConditionWatchOutcome, DEFAULT_INTERVAL_SECS,
    DEFAULT_MAX_CONSECUTIVE_ERRORS, MAX_CAPTURED_OUTPUT_BYTES, MIN_INTERVAL_SECS,
};
use tcode_core::control::action;
use tcode_core::pull_request_watch::PendingWake;

const TICK_SPACING: Duration = Duration::from_secs(1);

type WatchKey = (String, String);

struct RunningCheck {
    run_id: u64,
    _task: HostTask<()>,
}

#[derive(Default)]
pub(super) struct ConditionWatchRuntime {
    next_run_id: u64,
    running: HashMap<WatchKey, RunningCheck>,
    worker: Option<HostTask<()>>,
}

enum CommandOutcome {
    Output(CommandOutput),
    Error(String),
    TimedOut,
}

#[derive(Serialize)]
struct ConditionWatchView<'a> {
    id: &'a str,
    command: &'a str,
    cwd: &'a Path,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<&'a str>,
    mode: ConditionWatchMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    interval_secs: Option<u64>,
    until: &'a ConditionMatcher,
    #[serde(skip_serializing_if = "Option::is_none")]
    fail_when: Option<&'a ConditionMatcher>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_attempts: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeout_secs: Option<u64>,
    max_consecutive_errors: u32,
    attempts: u32,
    consecutive_errors: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_summary: Option<&'a str>,
    paused: bool,
    pending_wake: bool,
}

impl<'a> From<&'a ConditionWatch> for ConditionWatchView<'a> {
    fn from(watch: &'a ConditionWatch) -> Self {
        Self {
            id: &watch.id,
            command: &watch.command,
            cwd: &watch.cwd,
            label: watch.label.as_deref(),
            mode: watch.mode,
            interval_secs: (watch.mode == ConditionWatchMode::Poll).then_some(watch.interval_secs),
            until: &watch.until,
            fail_when: watch.fail_when.as_ref(),
            max_attempts: watch.max_attempts,
            timeout_secs: watch.timeout_secs,
            max_consecutive_errors: watch.max_consecutive_errors,
            attempts: watch.attempts,
            consecutive_errors: watch.consecutive_errors,
            last_exit_code: watch.last_exit_code,
            last_summary: watch.last_summary.as_deref(),
            paused: watch.paused,
            pending_wake: watch.pending_wake.is_some(),
        }
    }
}

#[derive(Serialize)]
struct CancelConditionWatchAnswer {
    removed: Vec<String>,
    unknown: Vec<String>,
}

fn shell_command(command: &str) -> smol::process::Command {
    #[cfg(windows)]
    {
        let mut cmd = tcode_services::process::async_command("cmd");
        cmd.args(["/C", command]);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = tcode_services::process::async_command("sh");
        cmd.args(["-c", command]);
        cmd
    }
}

async fn read_capped<R: smol::io::AsyncRead + Unpin>(
    mut reader: R,
) -> std::io::Result<(String, bool)> {
    use smol::io::AsyncReadExt as _;
    let mut out = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 4096];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        let room = MAX_CAPTURED_OUTPUT_BYTES.saturating_sub(out.len());
        if room > 0 {
            let take = n.min(room);
            out.extend_from_slice(&buf[..take]);
            if take < n {
                truncated = true;
            }
        } else {
            truncated = true;
        }
    }
    Ok((String::from_utf8_lossy(&out).into_owned(), truncated))
}

async fn run_check(command: String, cwd: PathBuf) -> Result<CommandOutput, String> {
    let mut cmd = shell_command(&command);
    cmd.current_dir(&cwd)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|error| format!("failed to spawn command: {error}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let read_out = async {
        match stdout {
            Some(stream) => read_capped(stream).await,
            None => Ok((String::new(), false)),
        }
    };
    let read_err = async {
        match stderr {
            Some(stream) => read_capped(stream).await,
            None => Ok((String::new(), false)),
        }
    };
    let ((out_res, err_res), status_res) =
        smol::future::zip(smol::future::zip(read_out, read_err), child.status()).await;
    let status = status_res.map_err(|error| format!("failed to wait for command: {error}"))?;
    let (stdout, out_truncated) =
        out_res.map_err(|error| format!("failed to read stdout: {error}"))?;
    let (stderr, err_truncated) =
        err_res.map_err(|error| format!("failed to read stderr: {error}"))?;
    Ok(CommandOutput {
        exit_code: status.code(),
        stdout,
        stderr,
        truncated: out_truncated || err_truncated,
    })
}

fn redact_output(output: &CommandOutput) -> (Option<String>, Option<String>) {
    let (stdout, _) = tcode_services::thread_index::redact(&output.stdout);
    let (stderr, _) = tcode_services::thread_index::redact(&output.stderr);
    let stdout = (!stdout.trim().is_empty()).then_some(stdout);
    let stderr = (!stderr.trim().is_empty()).then_some(stderr);
    (stdout, stderr)
}

fn redacted_summary(output: &CommandOutput, stdout: Option<&str>, stderr: Option<&str>) -> String {
    CommandOutput {
        exit_code: output.exit_code,
        stdout: stdout.unwrap_or_default().to_owned(),
        stderr: stderr.unwrap_or_default().to_owned(),
        truncated: output.truncated,
    }
    .summary()
}

fn resolve_cwd(base: &Path, requested: Option<&str>) -> Result<PathBuf, String> {
    let candidate = match requested.map(str::trim).filter(|raw| !raw.is_empty()) {
        None => base.to_path_buf(),
        Some(raw) => {
            let path = PathBuf::from(raw);
            if path.is_absolute() {
                path
            } else {
                base.join(path)
            }
        }
    };
    if !candidate.is_dir() {
        return Err(format!(
            "working directory does not exist: {}",
            candidate.display()
        ));
    }
    Ok(candidate)
}

struct WakeOutput<'a> {
    stdout: Option<&'a str>,
    stderr: Option<&'a str>,
    truncated: bool,
}

fn prepare_wake(
    watch: &mut ConditionWatch,
    outcome: ConditionWatchOutcome,
    reason: &str,
    output: Option<WakeOutput<'_>>,
) -> (String, ConditionWatchOutcome, PendingWake) {
    let label = watch.display_label().to_owned();
    let (stdout, stderr, truncated) = match output {
        Some(output) => (output.stdout, output.stderr, output.truncated),
        None => (None, None, false),
    };
    let text = watch::format_wake_message(watch, outcome, reason, stdout, stderr, truncated);
    let pending = PendingWake {
        id: uuid::Uuid::new_v4().to_string(),
        text,
        last: true,
    };
    watch.pending_wake = Some(pending.clone());
    (label, outcome, pending)
}

impl AppState {
    pub(crate) fn start_condition_watch_worker(&mut self, cx: &mut HostCx) {
        let host = cx.clone();
        self.condition_watches.worker = Some(cx.spawn_background(async move {
            loop {
                let Ok(()) = host
                    .enqueue_and_wait(|state, cx| state.sweep_condition_watches(cx))
                    .await
                else {
                    break;
                };
                host.clock().timer(TICK_SPACING).await;
            }
        }));
    }

    pub(super) fn stop_condition_watch_worker(&mut self) {
        self.condition_watches.worker = None;
        self.condition_watches.running.clear();
    }

    pub(super) fn op_watch_condition(
        &mut self,
        caller: &Caller,
        params: WatchConditionParams,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        let mut meta = self.find_meta(&caller.thread_id).ok_or("unknown thread")?;
        if meta.is_subagent() || meta.remote_parent.is_some() {
            return Err(
                "This thread is a subagent, so it cannot register condition watches. Its parent thread owns watches: finish your task and report back instead."
                    .into(),
            );
        }
        if meta.archived_at.is_some() {
            return Err("This thread is archived, so it cannot watch conditions.".into());
        }
        if meta.is_settled() {
            return Err("This thread is settled. Unsettle it before starting a new watch.".into());
        }
        let request_id = match params.request_id {
            Some(raw) => {
                if !watch::valid_request_id(&raw) {
                    return Err(
                        "request_id must be non-empty and contain only ASCII letters, digits, '.', '_', ':', or '-'"
                            .into(),
                    );
                }
                Some(raw)
            }
            None => None,
        };
        if let Some(existing) = request_id.as_deref().and_then(|request_id| {
            meta.condition_watches
                .iter()
                .find(|watch| watch.id == request_id)
        }) {
            return serde_json::to_value(ConditionWatchView::from(existing))
                .map_err(|error| error.to_string());
        }
        let command = params.command.trim().to_owned();
        if command.is_empty() {
            return Err("watch_condition needs a non-empty command".into());
        }
        let cwd = resolve_cwd(&meta.cwd, params.cwd.as_deref())?;
        let mode = params.mode.unwrap_or_default();
        let interval_secs = params.interval_secs.unwrap_or(DEFAULT_INTERVAL_SECS);
        if mode == ConditionWatchMode::Poll && interval_secs < MIN_INTERVAL_SECS {
            return Err(format!(
                "interval_secs must be at least {MIN_INTERVAL_SECS} seconds"
            ));
        }
        if params.max_attempts == Some(0) {
            return Err("max_attempts must be at least 1".into());
        }
        if params.timeout_secs == Some(0) {
            return Err("timeout_secs must be at least 1".into());
        }
        let max_consecutive_errors = params
            .max_consecutive_errors
            .unwrap_or(DEFAULT_MAX_CONSECUTIVE_ERRORS);
        if max_consecutive_errors == 0 {
            return Err("max_consecutive_errors must be at least 1".into());
        }
        let until = params
            .until
            .unwrap_or_else(ConditionMatcher::default_success);
        until.validate()?;
        if let Some(fail_when) = &params.fail_when {
            fail_when.validate()?;
        }
        if mode == ConditionWatchMode::Exit
            && (until.output_changed || params.fail_when.as_ref().is_some_and(|m| m.output_changed))
        {
            return Err("output_changed is only supported in poll mode".into());
        }
        let now_ms = cx.clock().unix_millis();
        let deadline_ms = params
            .timeout_secs
            .map(|secs| now_ms.saturating_add(secs.saturating_mul(1000)));
        let raw_label = params
            .label
            .map(|label| label.trim().to_owned())
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| command.clone());
        let (label, _) = tcode_services::thread_index::redact(&raw_label);
        let watch = ConditionWatch {
            id: request_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            command,
            cwd,
            label: Some(label),
            mode,
            interval_secs,
            until,
            fail_when: params.fail_when,
            max_attempts: params.max_attempts,
            timeout_secs: params.timeout_secs,
            max_consecutive_errors,
            started_at_ms: now_ms,
            deadline_ms,
            attempts: 0,
            consecutive_errors: 0,
            baseline_output: None,
            last_checked_at_ms: None,
            last_exit_code: None,
            last_summary: None,
            paused: false,
            pending_wake: None,
        };
        let answer = serde_json::to_value(ConditionWatchView::from(&watch))
            .map_err(|error| error.to_string())?;
        let id = watch.id.clone();
        meta.condition_watches.push(watch);
        self.store_meta(meta, cx);
        self.audit(
            caller,
            &caller.thread_id,
            action::WATCH_CONDITION,
            Some(id),
            cx,
        );
        self.sweep_condition_watches(cx);
        Ok(answer)
    }

    pub(super) fn op_list_condition_watches(
        &self,
        caller: &Caller,
    ) -> Result<serde_json::Value, String> {
        let meta = self.find_meta(&caller.thread_id).ok_or("unknown thread")?;
        let watches: Vec<ConditionWatchView<'_>> = meta
            .condition_watches
            .iter()
            .map(ConditionWatchView::from)
            .collect();
        serde_json::to_value(serde_json::json!({ "watches": watches }))
            .map_err(|error| error.to_string())
    }

    pub(super) fn op_cancel_condition_watch(
        &mut self,
        caller: &Caller,
        params: CancelConditionWatchParams,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        let (removed, unknown) =
            self.cancel_condition_watches_inner(&caller.thread_id, &params.ids, cx);
        if !removed.is_empty() {
            self.audit(
                caller,
                &caller.thread_id,
                action::CANCEL_CONDITION_WATCH,
                Some(removed.join(", ")),
                cx,
            );
        }
        serde_json::to_value(CancelConditionWatchAnswer { removed, unknown })
            .map_err(|error| error.to_string())
    }

    pub(crate) fn cancel_condition_watches(
        &mut self,
        thread: &str,
        ids: &[String],
        cx: &mut HostCx,
    ) {
        self.cancel_condition_watches_inner(thread, ids, cx);
    }

    fn cancel_condition_watches_inner(
        &mut self,
        thread: &str,
        ids: &[String],
        cx: &mut HostCx,
    ) -> (Vec<String>, Vec<String>) {
        let Some(mut meta) = self.find_meta(thread) else {
            return (Vec::new(), ids.to_vec());
        };
        let mut unique_ids = Vec::new();
        for id in ids {
            if !unique_ids.contains(id) {
                unique_ids.push(id.clone());
            }
        }
        let (removed, unknown): (Vec<String>, Vec<String>) = unique_ids
            .into_iter()
            .partition(|id| meta.condition_watches.iter().any(|watch| &watch.id == id));
        if !removed.is_empty() {
            meta.condition_watches
                .retain(|watch| !removed.contains(&watch.id));
            for id in &removed {
                self.condition_watches
                    .running
                    .remove(&(thread.to_owned(), id.clone()));
                self.discard_condition_watch_wakes(thread, Some(id));
            }
            self.store_meta(meta, cx);
        }
        (removed, unknown)
    }

    pub(crate) fn set_condition_watches_paused(
        &mut self,
        thread: &str,
        watch_id: Option<&str>,
        paused: bool,
        cx: &mut HostCx,
    ) {
        let Some(mut meta) = self.find_meta(thread) else {
            return;
        };
        if watch_id.is_none() {
            let mut changed = meta.condition_watches_paused != paused;
            meta.condition_watches_paused = paused;
            if paused {
                for watch in &meta.condition_watches {
                    self.condition_watches
                        .running
                        .remove(&(thread.to_owned(), watch.id.clone()));
                }
            }
            for watch in &mut meta.condition_watches {
                if watch.paused != paused {
                    watch.paused = paused;
                    changed = true;
                }
            }
            if changed {
                self.store_meta(meta, cx);
                if !paused {
                    self.sweep_condition_watches(cx);
                }
            }
            return;
        }
        let mut changed = false;
        for watch in &mut meta.condition_watches {
            if watch_id.is_some_and(|id| id != watch.id) {
                continue;
            }
            if watch.paused != paused {
                watch.paused = paused;
                changed = true;
            }
            if paused {
                self.condition_watches
                    .running
                    .remove(&(thread.to_owned(), watch.id.clone()));
            }
        }
        if changed {
            self.store_meta(meta, cx);
            if !paused {
                self.sweep_condition_watches(cx);
            }
        }
    }

    pub(super) fn pause_condition_watches(&mut self, thread: &str, cx: &mut HostCx) {
        let Some(mut meta) = self.find_meta(thread) else {
            return;
        };
        if !meta.condition_watches_paused {
            meta.condition_watches_paused = true;
            for watch in &meta.condition_watches {
                self.condition_watches
                    .running
                    .remove(&(thread.to_owned(), watch.id.clone()));
            }
            self.store_meta(meta, cx);
        }
    }

    pub(super) fn resume_condition_watches(&mut self, thread: &str, cx: &mut HostCx) {
        let Some(mut meta) = self
            .find_meta(thread)
            .filter(|meta| meta.condition_watches_paused)
        else {
            return;
        };
        meta.condition_watches_paused = false;
        self.store_meta(meta, cx);
        self.sweep_condition_watches(cx);
    }

    pub(super) fn end_condition_watches(&mut self, meta: &mut SessionMeta) -> usize {
        meta.condition_watches_paused = false;
        let ended = meta
            .condition_watches
            .iter()
            .filter(|watch| watch.active())
            .count();
        if !meta.condition_watches.is_empty() {
            for watch in &meta.condition_watches {
                self.condition_watches
                    .running
                    .remove(&(meta.id.clone(), watch.id.clone()));
            }
            meta.condition_watches.clear();
            self.discard_condition_watch_wakes(&meta.id, None);
        }
        ended
    }

    pub(super) fn drop_condition_watches_for(&mut self, ids: &HashSet<&str>) {
        self.condition_watches
            .running
            .retain(|(thread, _), _| !ids.contains(thread.as_str()));
    }

    pub(super) fn sweep_condition_watches(&mut self, cx: &mut HostCx) {
        let now_ms = cx.clock().unix_millis();
        let mut to_end = Vec::new();
        let mut to_deliver = Vec::new();
        let mut to_timeout = Vec::new();
        let mut to_launch = Vec::new();

        for meta in &self.sessions {
            if meta.condition_watches.is_empty() {
                continue;
            }
            if meta.archived_at.is_some()
                || meta.is_settled()
                || meta.is_subagent()
                || meta.remote_parent.is_some()
            {
                to_end.push(meta.id.clone());
                continue;
            }
            if meta.condition_watches_paused {
                continue;
            }
            for watch in &meta.condition_watches {
                if watch.paused {
                    continue;
                }
                if let Some(wake) = &watch.pending_wake {
                    to_deliver.push((meta.id.clone(), watch.id.clone(), wake.clone()));
                    continue;
                }
                if watch.timed_out(now_ms) {
                    to_timeout.push((meta.id.clone(), watch.id.clone()));
                    continue;
                }
                let key = (meta.id.clone(), watch.id.clone());
                if !self.condition_watches.running.contains_key(&key) && watch.is_due(now_ms) {
                    let remaining_ms = watch
                        .deadline_ms
                        .map(|deadline| deadline.saturating_sub(now_ms));
                    to_launch.push((
                        meta.id.clone(),
                        watch.id.clone(),
                        watch.command.clone(),
                        watch.cwd.clone(),
                        remaining_ms,
                    ));
                }
            }
        }

        for thread in to_end {
            if let Some(mut meta) = self.find_meta(&thread) {
                self.end_condition_watches(&mut meta);
                self.store_meta(meta, cx);
            }
        }

        for (thread, watch_id, wake) in to_deliver {
            self.deliver_condition_watch_wake(&thread, &watch_id, &wake, cx);
        }

        for (thread, watch_id) in to_timeout {
            self.condition_watches
                .running
                .remove(&(thread.clone(), watch_id.clone()));
            self.fire_timeout(&thread, &watch_id, now_ms, cx);
        }

        for (thread, watch_id, command, cwd, remaining_ms) in to_launch {
            self.condition_watches.next_run_id = self.condition_watches.next_run_id.wrapping_add(1);
            let run_id = self.condition_watches.next_run_id;
            let timeout = remaining_ms.map(|ms| cx.clock().timer(Duration::from_millis(ms)));
            let host = cx.clone();
            let task_thread = thread.clone();
            let task_watch_id = watch_id.clone();
            let task = cx.spawn_background(async move {
                let outcome = match timeout {
                    Some(timeout) => {
                        smol::future::or(
                            async {
                                timeout.await;
                                CommandOutcome::TimedOut
                            },
                            async {
                                match run_check(command, cwd).await {
                                    Ok(output) => CommandOutcome::Output(output),
                                    Err(error) => CommandOutcome::Error(error),
                                }
                            },
                        )
                        .await
                    }
                    None => match run_check(command, cwd).await {
                        Ok(output) => CommandOutcome::Output(output),
                        Err(error) => CommandOutcome::Error(error),
                    },
                };
                let _ = host
                    .enqueue_and_wait(move |state, cx| {
                        state.finish_condition_watch_attempt(
                            &task_thread,
                            &task_watch_id,
                            run_id,
                            outcome,
                            cx,
                        );
                    })
                    .await;
            });
            self.condition_watches.running.insert(
                (thread, watch_id),
                RunningCheck {
                    run_id,
                    _task: task,
                },
            );
        }
    }

    fn finish_condition_watch_attempt(
        &mut self,
        thread: &str,
        watch_id: &str,
        run_id: u64,
        outcome: CommandOutcome,
        cx: &mut HostCx,
    ) {
        let key = (thread.to_owned(), watch_id.to_owned());
        if self
            .condition_watches
            .running
            .get(&key)
            .is_none_or(|running| running.run_id != run_id)
        {
            return;
        }
        self.condition_watches.running.remove(&key);

        let Some(mut meta) = self.find_meta(thread).filter(|meta| {
            meta.archived_at.is_none() && !meta.is_settled() && !meta.condition_watches_paused
        }) else {
            return;
        };
        let Some(watch) = meta
            .condition_watches
            .iter_mut()
            .find(|watch| watch.id == watch_id && !watch.paused && watch.pending_wake.is_none())
        else {
            return;
        };

        let now_ms = cx.clock().unix_millis();
        match outcome {
            CommandOutcome::TimedOut => {
                watch.last_checked_at_ms = Some(now_ms);
                watch.last_summary = Some("timeout elapsed".into());
                let fired = prepare_wake(
                    watch,
                    ConditionWatchOutcome::TimedOut,
                    "timeout elapsed before condition matched",
                    None,
                );
                self.store_meta(meta, cx);
                self.emit_prepared_wake(thread, watch_id, fired, cx);
            }
            CommandOutcome::Error(error) => {
                let (error, _) = tcode_services::thread_index::redact(&error);
                let evaluation = watch::evaluate_attempt(watch, Err(error), now_ms);
                let fired = match evaluation {
                    CheckEvaluation::Fire { outcome, reason } => {
                        Some(prepare_wake(watch, outcome, &reason, None))
                    }
                    CheckEvaluation::Continue => None,
                };
                self.store_meta(meta, cx);
                if let Some(fired) = fired {
                    self.emit_prepared_wake(thread, watch_id, fired, cx);
                }
            }
            CommandOutcome::Output(output) => {
                let (stdout, stderr) = redact_output(&output);
                let summary = redacted_summary(&output, stdout.as_deref(), stderr.as_deref());
                let truncated = output.truncated;
                let evaluation = watch::evaluate_attempt(watch, Ok(output), now_ms);
                watch.last_summary = Some(summary);
                let fired = match evaluation {
                    CheckEvaluation::Fire { outcome, reason } => Some(prepare_wake(
                        watch,
                        outcome,
                        &reason,
                        Some(WakeOutput {
                            stdout: stdout.as_deref(),
                            stderr: stderr.as_deref(),
                            truncated,
                        }),
                    )),
                    CheckEvaluation::Continue => None,
                };
                self.store_meta(meta, cx);
                if let Some(fired) = fired {
                    self.emit_prepared_wake(thread, watch_id, fired, cx);
                }
            }
        }
    }

    fn fire_timeout(&mut self, thread: &str, watch_id: &str, now_ms: u64, cx: &mut HostCx) {
        let Some(mut meta) = self.find_meta(thread).filter(|meta| {
            meta.archived_at.is_none() && !meta.is_settled() && !meta.condition_watches_paused
        }) else {
            return;
        };
        let Some(watch) = meta
            .condition_watches
            .iter_mut()
            .find(|watch| watch.id == watch_id && !watch.paused && watch.pending_wake.is_none())
        else {
            return;
        };
        watch.last_checked_at_ms = Some(now_ms);
        watch.last_summary = Some("timeout elapsed".into());
        let fired = prepare_wake(
            watch,
            ConditionWatchOutcome::TimedOut,
            "timeout elapsed before condition matched",
            None,
        );
        self.store_meta(meta, cx);
        self.emit_prepared_wake(thread, watch_id, fired, cx);
    }

    fn emit_prepared_wake(
        &mut self,
        thread: &str,
        watch_id: &str,
        (label, outcome, pending): (String, ConditionWatchOutcome, PendingWake),
        cx: &mut HostCx,
    ) {
        self.deliver_condition_watch_wake(thread, watch_id, &pending, cx);
        emit_runtime(
            cx,
            RuntimeEvent::Toast(RuntimeToast::ConditionWatch {
                session_id: thread.to_owned(),
                watch_id: watch_id.to_owned(),
                label,
                outcome,
            }),
        );
    }

    fn deliver_condition_watch_wake(
        &mut self,
        thread: &str,
        watch_id: &str,
        wake: &PendingWake,
        cx: &mut HostCx,
    ) {
        let kind = QueuedMessageKind::ConditionWatchWake {
            watch_id: watch_id.to_owned(),
            id: wake.id.clone(),
        };
        if self.resident(thread).is_some_and(|session| {
            session.queue.iter().any(|message| message.kind == kind)
                || session
                    .pending_steers
                    .iter()
                    .any(|steer| steer.kind == kind)
        }) {
            return;
        }
        if let Some(session) = self
            .resident_mut(thread)
            .filter(|session| session.steers_now())
        {
            let mut steer_cx = cx.clone();
            steer_cx.author = None;
            steer_cx.delivery_key = Some(wake.id.clone());
            let message = session.host_message(
                MessageOrigin::Server,
                wake.text.clone(),
                kind.clone(),
                &steer_cx,
            );
            if self.steer_message(thread, message, cx).is_ok() {
                return;
            }
        }
        let text = wake.text.clone();
        let envelope = Envelope::from_host(cx);
        self.queue_automatic_turn(
            thread,
            move |session| {
                session.push_server_message(text, kind);
                session.seal_last(envelope);
            },
            cx,
        );
    }

    pub(super) fn acknowledge_condition_watch_wake(
        &mut self,
        thread: &str,
        watch_id: &str,
        wake_id: &str,
        cx: &mut HostCx,
    ) {
        let Some(mut meta) = self.find_meta(thread) else {
            return;
        };
        let before = meta.condition_watches.len();
        meta.condition_watches.retain(|watch| {
            !(watch.id == watch_id
                && watch
                    .pending_wake
                    .as_ref()
                    .is_some_and(|wake| wake.id == wake_id))
        });
        if meta.condition_watches.len() != before {
            self.store_meta(meta, cx);
        }
    }

    pub(super) fn discard_condition_watch_wakes(&mut self, thread: &str, watch_id: Option<&str>) {
        if let Some(session) = self.resident_mut(thread) {
            let in_flight = session.delivery_in_flight;
            session.queue.retain(|message| {
                Some(message.id) == in_flight
                    || !matches!(
                        &message.kind,
                        QueuedMessageKind::ConditionWatchWake { watch_id: wake, .. }
                            if watch_id.is_none_or(|id| id == wake)
                    )
            });
        }
    }
}

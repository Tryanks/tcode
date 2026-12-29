use super::{HostPlugin, Mounted, Tools};
use crate::app::control::{Caller, RESPONSE_CAP, control_dtos, tail};
use crate::app::machines::moves::project_moving;
use crate::app::orchestrate::pump_channel;
use crate::app::space_policy::refused_in_space;
use crate::app::{AgentEvent, AppState, MAX_TERMINALS_PER_SESSION, TerminalSpawnAction};
use crate::host::HostCx;
use crate::terminal::TerminalEntry;
use std::sync::Arc;
use std::time::Duration;
use tcode_core::control::{ControlAction, Reach, action, recorded};
use tcode_core::notice::{TerminalEnding, terminal_notice_text};
use tcode_core::plugin::TERMINAL;
use tcode_core::project::{SessionMeta, TerminalRun};
use tcode_protocol::BackgroundTaskStatus;
use tcode_services::thread_index::{fence, redact};
use terminal_mcp::TerminalOp;

pub(super) const PLUGIN: HostPlugin = HostPlugin {
    id: TERMINAL,
    tools: Tools {
        server: agent::McpRegistration::SERVER_NAME_TERMINAL,
        instructions: terminal_mcp::INSTRUCTIONS,
        descriptions: terminal_mcp::tool_descriptions,
        mount,
    },
};

const ROW_PREFIX: &str = "terminal:";
const LABEL_CHARS: usize = 80;

#[derive(Debug)]
pub(in crate::app) struct ModelRun {
    pub command: String,
    pub label: Option<String>,
    pub deadline: Option<u32>,
}

fn one_line_label(label: &str) -> Option<String> {
    let (label, _) = redact(label);
    let line = label.split_whitespace().collect::<Vec<_>>().join(" ");
    let kept: String = line.chars().take(LABEL_CHARS).collect();
    Some(kept).filter(|kept| !kept.is_empty())
}

pub(in crate::app) fn names_a_run(task_id: &str) -> bool {
    task_id.starts_with(ROW_PREFIX)
}

pub(in crate::app) fn run_rows(state: &AppState, meta: &SessionMeta) -> Vec<BackgroundTaskStatus> {
    let Some(workspace) = state.terminals_of(&meta.id) else {
        return Vec::new();
    };
    meta.terminal_runs
        .iter()
        .filter_map(|run| Some((run, workspace.terminal(run.terminal_id)?)))
        .filter_map(|(run, entry)| {
            Some(BackgroundTaskStatus {
                task: agent::BackgroundTask {
                    id: format!("{ROW_PREFIX}{}", entry.id),
                    name: entry.command.clone()?,
                    kind: agent::BackgroundKind::Command,
                    item_id: None,
                    started_at: entry.started_at,
                    started_reported: true,
                },
                listed: true,
                stopping_since: None,
                ended: false,
                terminal: Some(entry.id),
                label: run.label.clone(),
            })
        })
        .collect()
}

pub(in crate::app) fn stop_runs(
    state: &mut AppState,
    thread_id: &str,
    task_id: Option<&str>,
    cx: &HostCx,
) -> bool {
    let named: Vec<u64> = match task_id {
        Some(id) => match id.strip_prefix(ROW_PREFIX) {
            Some(terminal) => terminal.parse().into_iter().collect(),
            None => return false,
        },
        None if !state.may_use_terminals(&cx.principal) => return false,
        None => {
            let runs = state.terminal_runs_of(thread_id);
            runs.iter().map(|run| run.terminal_id).collect()
        }
    };
    if named.is_empty() {
        return task_id.is_some();
    }
    stop(state, thread_id, &named, TerminalEnding::Stopped);
    true
}

fn stop(state: &mut AppState, thread_id: &str, named: &[u64], told: TerminalEnding) {
    let workspace = state.terminals_of_mut(thread_id);
    for entry in workspace.terminals.iter_mut().filter(|entry| {
        named.contains(&entry.id) && !entry.in_drawer() && entry.terminal.exit().is_none()
    }) {
        entry.stopped.get_or_insert(told);
        entry.terminal.kill();
    }
}

fn stop_at_deadline(thread_id: String, terminal_id: u64, secs: u32, cx: &HostCx) {
    let due = cx.clock().timer(Duration::from_secs(secs.into()));
    let host_cx = cx.clone();
    cx.spawn_detached(async move {
        due.await;
        host_cx.enqueue(move |state, _| {
            let runs = state.terminal_runs_of(&thread_id);
            if runs.iter().any(|run| run.terminal_id == terminal_id) {
                let told = TerminalEnding::Deadline(secs);
                stop(state, &thread_id, &[terminal_id], told);
            }
        });
    });
}

pub(in crate::app) fn release_runs(state: &mut AppState, thread_id: &str, cx: &mut HostCx) {
    let runs = state.terminal_runs_of(thread_id);
    state.forget_terminal_runs(thread_id, cx);
    let Some(workspace) = state.terminals_of(thread_id) else {
        return;
    };
    for entry in runs
        .iter()
        .filter_map(|run| workspace.terminal(run.terminal_id))
    {
        entry.terminal.kill();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum RunEnding {
    Exit,
    ClosedByUser,
    RestartedByUser,
    Released,
}

impl RunEnding {
    fn told(self, entry: &TerminalEntry) -> Option<TerminalEnding> {
        Some(match (self, entry.terminal.exit(), entry.stopped) {
            (Self::Released, ..) | (Self::Exit, None, _) => return None,
            (_, Some(_), Some(stopped)) => stopped,
            (_, Some(Some(code)), None) => TerminalEnding::Exited(code),
            (_, Some(None), None) => TerminalEnding::Ended,
            (Self::ClosedByUser, None, _) => TerminalEnding::Closed,
            (Self::RestartedByUser, None, _) => TerminalEnding::Restarted,
        })
    }
}

fn mount(host: &mut mcp_host::Host) -> Mounted {
    let server = terminal_mcp::start(host);
    let requests = server.requests;
    Mounted {
        url: server.url,
        tokens: Box::new(server.tokens),
        offered: server.offered,
        calls: Some(Box::new(move |_, cx| {
            pump_channel(Some(requests), cx, AppState::handle_terminal_request);
        })),
    }
}

control_dtos! {
    struct TerminalAnswer { terminal: u64, state: &'static str }
    struct TerminalFacts {
        terminal: u64, ?title: String, state: &'static str, ?exit_code: i32, ?command: String,
        ?label: String, by_model: bool,
    }
    struct ListAnswer { terminals: Vec<TerminalFacts>, limit: usize }
    struct ReadAnswer {
        terminal: u64, ?thread_id: String, ?title: String, state: &'static str, ?exit_code: i32,
        %redacted: usize, lines: usize, earlier_lines: usize, lost_lines: u64, text: String,
    }
}

type Reply = async_channel::Sender<Result<String, String>>;

fn json<T: serde::Serialize>(answer: &T) -> Result<String, String> {
    serde_json::to_string(answer).map_err(|error| error.to_string())
}

fn state_of(entry: &TerminalEntry) -> (&'static str, Option<i32>) {
    match entry.terminal.exit() {
        Some(code) => ("exited", code),
        None if entry.command.is_some() => ("running", None),
        None => ("shell", None),
    }
}

fn not_in_thread(terminal: u64) -> String {
    format!("no terminal {terminal} in this thread; terminal_list lists them")
}

fn not_readable(terminal: u64) -> String {
    format!(
        "no terminal {terminal} that this thread may read: terminal_list lists this thread's, \
         and another thread's is read only where tcode_control is on for you and that thread is \
         open to you"
    )
}

struct Excerpt {
    text: String,
    lines: usize,
    earlier: usize,
}

fn excerpt(held: &str, lines: Option<u32>, skip: u32) -> Excerpt {
    let held: Vec<&str> = held.lines().collect();
    let end = held.len().saturating_sub(skip as usize);
    let start = lines.map_or(0, |lines| end.saturating_sub(lines as usize));
    let asked = held[start..end].join("\n");
    let (kept, _) = tail(&asked, RESPONSE_CAP);
    let cut = asked[..asked.len() - kept.len()].matches('\n').count();
    Excerpt {
        text: kept.to_owned(),
        lines: end - start - cut,
        earlier: start + cut,
    }
}

impl AppState {
    pub(in crate::app) fn handle_terminal_request(
        &mut self,
        request: terminal_mcp::Request,
        cx: &mut HostCx,
    ) {
        let terminal_mcp::Request {
            thread_id,
            op,
            reply,
        } = request;
        let answer = self
            .terminal_caller(&thread_id, &op)
            .and_then(|(meta, caller)| {
                Ok(match op {
                    TerminalOp::Open => {
                        self.spawn_model_terminal(meta, None, reply.clone(), cx)?;
                        None
                    }
                    TerminalOp::Run {
                        command,
                        label,
                        deadline,
                    } => {
                        if command.trim().is_empty() {
                            return Err("refused: command is empty".into());
                        }
                        if deadline == Some(0) {
                            return Err("refused: deadline is 0; give the seconds to wait as a \
                                        positive number, or leave it out"
                                .into());
                        }
                        let run = ModelRun {
                            command,
                            label: label.as_deref().and_then(one_line_label),
                            deadline,
                        };
                        self.spawn_model_terminal(meta, Some(run), reply.clone(), cx)?;
                        None
                    }
                    TerminalOp::List => Some(self.list_terminals(&caller)?),
                    TerminalOp::Type { terminal, text } => {
                        Some(self.type_into_terminal(&caller, terminal, text, cx)?)
                    }
                    TerminalOp::Read {
                        terminal,
                        lines,
                        skip,
                    } => Some(self.read_terminal(&caller, terminal, lines, skip.unwrap_or(0))?),
                    TerminalOp::Close { terminal } => {
                        Some(self.close_model_terminal(&caller, terminal, cx)?)
                    }
                })
            });
        if let Some(answer) = answer.transpose() {
            let _ = reply.try_send(answer);
        }
    }

    fn terminal_caller(
        &self,
        thread_id: &str,
        op: &TerminalOp,
    ) -> Result<(SessionMeta, Caller), String> {
        let meta = self.find_meta(thread_id).ok_or("unknown thread")?;
        if meta.archived_at.is_some() {
            return Err("this thread is archived".into());
        }
        let caller = self.caller_of(&meta);
        if caller
            .space
            .as_ref()
            .is_some_and(|space| !space.policy.terminals)
        {
            return Err(refused_in_space(
                op.tool_name(),
                "needs terminals, which the space does not allow",
            ));
        }
        Ok((meta, caller))
    }

    fn spawn_model_terminal(
        &mut self,
        meta: SessionMeta,
        run: Option<ModelRun>,
        reply: Reply,
        cx: &mut HostCx,
    ) -> Result<(), String> {
        if self.terminal_limit_reached(&meta.id) {
            return Err(format!(
                "refused: this thread already has {MAX_TERMINALS_PER_SESSION} terminals, the \
                 limit; close one you are done with using terminal_close, or ask the user to \
                 close one of theirs"
            ));
        }
        if self.thread_moving(&meta.id) {
            return Err(project_moving().message);
        }
        let action = TerminalSpawnAction::Model {
            run,
            space: self.turn_space_of(&meta.id),
            reach: self.turn_reach_of(&meta.id),
            reply,
        };
        self.schedule_terminal_spawn(meta.id, meta.cwd, action, cx);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::app) fn model_terminal_spawned(
        &mut self,
        thread_id: &str,
        run: Option<ModelRun>,
        space: Option<String>,
        reach: Reach,
        spawned: std::io::Result<term::Terminal>,
        reply: Reply,
        cx: &mut HostCx,
    ) -> Option<u64> {
        let Some(meta) = self
            .find_meta(thread_id)
            .filter(|meta| meta.archived_at.is_none() && meta.cancelled_at.is_none())
        else {
            let _ = reply.try_send(Err(
                "the thread was closed while the terminal was starting, and the terminal was \
                 ended with it"
                    .into(),
            ));
            return None;
        };
        let terminal = match spawned {
            Ok(terminal) => terminal,
            Err(error) => {
                let _ = reply.try_send(Err(format!("the terminal could not be started: {error}")));
                return None;
            }
        };
        if reply.is_closed() {
            return None;
        }
        let caller = self.caller_of(&meta);
        let (command, label, deadline) = match run {
            Some(run) => (Some(run.command), run.label, run.deadline),
            None => (None, None, None),
        };
        let id = self.terminals_of_mut(thread_id).push_by_model(
            terminal,
            command.clone(),
            cx.clock().unix_millis(),
        );
        let (called, state) = match &command {
            Some(_) => (action::TERMINAL_RUN, "running"),
            None => (action::TERMINAL_OPEN, "shell"),
        };
        if command.is_some() {
            self.owe_run(
                meta,
                TerminalRun {
                    terminal_id: id,
                    space,
                    reach: Some(reach),
                    label: label.clone(),
                },
                cx,
            );
        }
        if let Some(secs) = deadline {
            stop_at_deadline(thread_id.to_owned(), id, secs, cx);
        }
        self.record_terminal_call(&caller, called, id, label, command.as_deref(), cx);
        let _ = reply.try_send(json(&TerminalAnswer {
            terminal: id,
            state,
        }));
        Some(id)
    }

    fn owe_run(&mut self, meta: SessionMeta, run: TerminalRun, cx: &mut HostCx) {
        let id = meta.id.clone();
        if self.resident(&id).is_none() {
            self.load_background_session(meta, cx);
        }
        if let Some(session) = self.resident_mut(&id) {
            session.idle_since = None;
        }
        self.mutate_meta(&id, false, false, cx, |meta| {
            meta.terminal_runs.push(run);
            true
        });
    }

    fn terminal_runs_of(&self, thread_id: &str) -> Vec<TerminalRun> {
        self.find_meta(thread_id)
            .map(|meta| meta.terminal_runs)
            .unwrap_or_default()
    }

    pub(in crate::app) fn forget_terminal_runs(&mut self, thread_id: &str, cx: &mut HostCx) {
        self.mutate_meta(thread_id, false, false, cx, |meta| {
            !std::mem::take(&mut meta.terminal_runs).is_empty()
        });
    }

    pub(in crate::app) fn threads_owing_runs(&self) -> Vec<String> {
        self.sessions
            .iter()
            .filter(|meta| !meta.terminal_runs.is_empty())
            .map(|meta| meta.id.clone())
            .collect()
    }

    pub(in crate::app) fn forget_all_terminal_runs(&mut self, cx: &mut HostCx) {
        for id in self.threads_owing_runs() {
            self.forget_terminal_runs(&id, cx);
        }
    }

    pub(in crate::app) fn terminal_exited(
        &mut self,
        thread_id: &str,
        terminal_id: u64,
        terminal: &std::sync::Weak<term::Terminal>,
        cx: &mut HostCx,
    ) {
        if self
            .terminals_of(thread_id)
            .and_then(|workspace| workspace.terminal(terminal_id))
            .is_some_and(|entry| std::ptr::eq(Arc::as_ptr(&entry.terminal), terminal.as_ptr()))
        {
            self.end_run(thread_id, terminal_id, RunEnding::Exit, cx);
        }
    }

    pub(in crate::app) fn end_run(
        &mut self,
        thread_id: &str,
        terminal_id: u64,
        ending: RunEnding,
        cx: &mut HostCx,
    ) {
        if self.suspending() && ending != RunEnding::Released {
            return;
        }
        let mut ended = None;
        self.mutate_meta(thread_id, false, false, cx, |meta| {
            let runs = &mut meta.terminal_runs;
            let at = runs.iter().position(|run| run.terminal_id == terminal_id);
            ended = at.map(|at| runs.remove(at));
            ended.is_some()
        });
        let Some(run) = ended else {
            return;
        };
        let text = self
            .terminals_of(thread_id)
            .and_then(|workspace| workspace.terminal(terminal_id))
            .and_then(|entry| {
                let command = entry.command.as_deref()?;
                Some(terminal_notice_text(
                    terminal_id,
                    ending.told(entry)?,
                    run.label.as_deref(),
                    command,
                ))
            });
        if let Some(text) = text {
            let mut cx = cx.clone();
            cx.space = run.space;
            cx.reach = run.reach;
            self.deliver_callback(thread_id, text, None, &mut cx);
        }
        self.background_work_changed(thread_id, cx);
    }

    fn record_terminal_call(
        &mut self,
        caller: &Caller,
        called: &str,
        terminal: u64,
        label: Option<String>,
        said: Option<&str>,
        cx: &mut HostCx,
    ) {
        let names_terminal = matches!(called, action::TERMINAL_INPUT | action::TERMINAL_CLOSE);
        let detail = names_terminal.then(|| terminal.to_string()).or(label);
        let (said, cut) = said.map(recorded).unzip();
        let (text, command) = match called {
            action::TERMINAL_INPUT => (said, None),
            _ => (None, said),
        };
        let record = ControlAction {
            terminal: Some(terminal),
            text,
            command,
            cut: cut.flatten(),
            ..self.control_action(caller, called, detail)
        };
        self.record_event(&caller.thread_id, &AgentEvent::ControlAction(record), cx);
    }

    fn own_terminal(&self, caller: &Caller, terminal: u64) -> Result<&TerminalEntry, String> {
        self.terminals_of(&caller.thread_id)
            .and_then(|workspace| workspace.terminal(terminal))
            .ok_or_else(|| not_in_thread(terminal))
    }

    fn list_terminals(&self, caller: &Caller) -> Result<String, String> {
        let runs = self.terminal_runs_of(&caller.thread_id);
        let label = |terminal: u64| {
            let run = runs.iter().find(|run| run.terminal_id == terminal)?;
            run.label.clone()
        };
        let terminals = self
            .terminals_of(&caller.thread_id)
            .into_iter()
            .flat_map(|workspace| &workspace.terminals)
            .map(|entry| {
                let (state, exit_code) = state_of(entry);
                TerminalFacts {
                    terminal: entry.id,
                    title: entry.command.is_none().then(|| entry.title()),
                    state,
                    exit_code,
                    command: entry.command.clone(),
                    label: label(entry.id),
                    by_model: entry.by_model,
                }
            })
            .collect();
        json(&ListAnswer {
            terminals,
            limit: MAX_TERMINALS_PER_SESSION,
        })
    }

    fn type_into_terminal(
        &mut self,
        caller: &Caller,
        terminal: u64,
        text: String,
        cx: &mut HostCx,
    ) -> Result<String, String> {
        let entry = self.own_terminal(caller, terminal)?;
        if entry.terminal.exit().is_some() {
            return Err(format!("terminal {terminal} has exited; nothing was typed"));
        }
        let (state, _) = state_of(entry);
        let typed = action::TERMINAL_INPUT;
        self.record_terminal_call(caller, typed, terminal, None, Some(&text), cx);
        self.write_terminal_input(terminal, text.into_bytes(), cx);
        let workspace = self.terminals_of_mut(&caller.thread_id);
        if let Some(entry) = workspace
            .terminals
            .iter_mut()
            .find(|entry| entry.id == terminal)
        {
            entry.typed_by_model = true;
        }
        json(&TerminalAnswer { terminal, state })
    }

    fn close_model_terminal(
        &mut self,
        caller: &Caller,
        terminal: u64,
        cx: &mut HostCx,
    ) -> Result<String, String> {
        let entry = self.own_terminal(caller, terminal)?;
        if !entry.by_model {
            return Err(format!(
                "refused: terminal {terminal} was not started by a model; terminal_close closes \
                 only terminals a model started in this thread"
            ));
        }
        let command = entry.command.clone();
        self.end_run(&caller.thread_id, terminal, RunEnding::Released, cx);
        self.terminals_of_mut(&caller.thread_id).remove(terminal);
        self.fill_open_drawer(&caller.thread_id, cx);
        let closed = action::TERMINAL_CLOSE;
        self.record_terminal_call(caller, closed, terminal, None, command.as_deref(), cx);
        Ok(serde_json::json!({"terminal": terminal, "closed": true}).to_string())
    }

    fn read_terminal(
        &self,
        caller: &Caller,
        terminal: u64,
        lines: Option<u32>,
        skip: u32,
    ) -> Result<String, String> {
        let reads_others = || {
            let meta = self.find_meta(&caller.thread_id);
            meta.is_some_and(|meta| self.control_offered(&meta))
        };
        let owner = self
            .terminal_owner(terminal)
            .filter(|owner| *owner == caller.thread_id || reads_others())
            .and_then(|owner| self.find_meta(owner))
            .ok_or_else(|| not_readable(terminal))?;
        let elsewhere = owner.id != caller.thread_id;
        if elsewhere && !self.open_to(caller, &owner) {
            return Err(format!(
                "refused: terminal {terminal} belongs to thread {}, which is closed to this thread",
                owner.id
            ));
        }
        let entry = self
            .terminals_of(&owner.id)
            .and_then(|workspace| workspace.terminal(terminal))
            .ok_or_else(|| not_readable(terminal))?;
        let (state, exit_code) = state_of(entry);
        let snapshot = entry.terminal.grid().peek_with_history();
        let (held, redacted) = redact(&snapshot.text_with_history());
        let excerpt = excerpt(&held, lines, skip);
        json(&ReadAnswer {
            terminal,
            thread_id: elsewhere.then_some(owner.id),
            title: elsewhere.then_some(owner.title),
            state,
            exit_code,
            redacted,
            lines: excerpt.lines,
            earlier_lines: excerpt.earlier,
            lost_lines: snapshot.lines_evicted,
            text: fence(&format!("terminal {terminal}"), &excerpt.text),
        })
    }
}

use crate::motion::STEP;
use crate::ui_prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

use agent::{ItemContent, ItemStatus, ProviderKind};
use gpui::{Action, Hsla, Subscription, WeakEntity};
use tcode_core::control::{RemoteChildOp, RemoteChildState};
use tcode_core::notice::{CallbackEvent, HostNotice};
use tcode_core::session::{EntryContent, LatestActivity};
use tcode_core::settlement::{AgentDelivery, AgentExecution};

use crate::chat::ChatView;
use crate::material::{self, StatusTone};
use crate::overlay::ConfirmSpec;
use crate::store::{Attention, SubThreadState, WorkspaceStore};
use crate::widgets::menu::DropdownMenu as _;
use crate::widgets::spinner::Spinner;
use crate::workflow_run::{Mirrors, PhaseHead, Run, RunAgent};
use gpui_base::PopoverState;
use gpui_base::StyledExt as _;

crate::tr_scope!("agents.");
crate::actions!(tcode_agents =>
    struct AgentOpen(String);
    struct AgentStop(String);
    struct AgentSettle(String);
    struct AgentCancel(String);
    struct AgentStopBackground(String);
    struct AgentRemoteOp { machine: String, thread_id: String, op: RemoteChildOp }
);

#[derive(Clone)]
struct RemoteAgent {
    machine: String,
    thread_id: String,
    pending: Option<RemoteChildOp>,
    state: RemoteChildState,
}

impl RemoteAgent {
    fn offers(&self, wanted: RemoteChildOp) -> bool {
        match self.pending {
            Some(RemoteChildOp::Cancel) => false,
            Some(pending) => pending != wanted,
            None => true,
        }
    }

    fn settles(&self) -> bool {
        matches!(
            self.state,
            RemoteChildState::Reported | RemoteChildState::Failed
        ) && self.offers(RemoteChildOp::Settle)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Settle {
    Here(String),
    Elsewhere { machine: String, thread_id: String },
}

#[derive(Clone)]
struct AgentRow {
    key: String,
    title: String,
    provider: Option<ProviderKind>,
    profile_id: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    execution: Option<AgentExecution>,
    state: SubThreadState,
    branch: Option<String>,
    archived: bool,
    activity: Option<LatestActivity>,
    preview: Option<String>,
    open: Option<String>,
    agent: Option<String>,
    stop_task: Option<String>,
    managed_by: Option<&'static str>,
    agent_type: Option<String>,
    started_at: Option<u64>,
    ended_at: Option<u64>,
    machine: Option<String>,
    note: Option<String>,
    elsewhere: Option<(String, String)>,
    remote: Option<RemoteAgent>,
    reused: bool,
    progress: Option<agent::SubagentProgress>,
}

impl AgentRow {
    fn line(&self) -> AgentLine {
        let running = self.execution.is_some_and(AgentExecution::running);
        AgentLine {
            key: self.key.clone(),
            title: self.title.clone(),
            state: self.state,
            model: self.model.clone(),
            effort: self.effort.clone(),
            progress: self.progress.as_ref().map(progress_label),
            branch: self.branch.clone(),
            activity: self.activity.clone(),
            preview: self.result(),
            running_since: self
                .started_at
                .filter(|started| running && !self.ended_at.is_some_and(|ended| ended >= *started)),
            elapsed: self.elapsed(),
            open: self.open.clone(),
            elsewhere: self.elsewhere.clone(),
            settle: self.settle(),
        }
    }

    fn detail(&self) -> String {
        [
            self.machine.as_deref(),
            self.provider
                .filter(|_| self.managed_by.is_none())
                .map(|provider| provider.display_name()),
            self.model.as_deref(),
            self.effort.as_deref(),
            self.progress.as_ref().map(progress_label).as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }

    fn result(&self) -> Option<String> {
        self.preview.clone().filter(|_| self.activity.is_none())
    }

    fn settle(&self) -> Option<Settle> {
        if let Some(remote) = &self.remote {
            return remote.settles().then(|| Settle::Elsewhere {
                machine: remote.machine.clone(),
                thread_id: remote.thread_id.clone(),
            });
        }
        self.agent
            .clone()
            .filter(|_| !self.archived && self.state.settles())
            .map(Settle::Here)
    }

    fn elapsed(&self) -> Option<String> {
        if self.execution.is_some_and(AgentExecution::running) {
            return None;
        }
        let started = self.started_at?;
        Some(crate::chat::format_elapsed_seconds(
            self.run_ended()?.saturating_sub(started),
        ))
    }

    fn clock_runs(&self) -> bool {
        self.execution.is_some_and(AgentExecution::running)
            && self.started_at.is_some()
            && self.run_ended().is_none()
    }

    fn run_ended(&self) -> Option<u64> {
        let started = self.started_at?;
        self.ended_at.filter(|ended| *ended >= started)
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct RunHead {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) state: SubThreadState,
    pub(crate) done: usize,
    pub(crate) total: usize,
    pub(crate) since: Option<u64>,
    pub(crate) ran: Option<u64>,
    live: bool,
    stop_task: Option<String>,
}

struct RunGroup {
    head: RunHead,
    phases: Vec<(Option<PhaseHead>, Vec<AgentRow>)>,
}

impl RunGroup {
    fn rows(&self) -> impl Iterator<Item = &AgentRow> {
        self.phases.iter().flat_map(|(_, rows)| rows)
    }
}

#[derive(Default)]
pub(crate) struct RunFolds(std::collections::HashMap<String, bool>);

impl RunFolds {
    fn chosen(&self, key: &str) -> Option<bool> {
        self.0.get(key).copied()
    }

    fn open(&self, run: &RunHead) -> bool {
        self.chosen(&run.key).unwrap_or(run.live)
    }

    fn phase_open(&self, phase: &PhaseHead) -> bool {
        phase.started() && self.chosen(&phase.key).unwrap_or(phase.opens)
    }

    pub(crate) fn set(&mut self, key: String, open: bool) {
        self.0.insert(key, open);
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

#[derive(Default)]
pub(crate) struct Agents {
    needs_settle: Vec<AgentRow>,
    running: Vec<AgentRow>,
    runs: Vec<RunGroup>,
    native: Vec<AgentRow>,
    done: Vec<AgentRow>,
    settled: Vec<AgentRow>,
    harness: Option<&'static str>,
}

impl Agents {
    pub(crate) fn of(store: &WorkspaceStore, parent_id: &str, cx: &App) -> Self {
        let live = store.sidebar_sessions();
        let parent = store.thread_meta(parent_id);
        let attention = |id: Option<&str>| {
            let id = id?;
            if store.pending_approval_for(id) {
                Some(Attention::Approval)
            } else if store.pending_user_input_for(id) {
                Some(Attention::Answer)
            } else {
                None
            }
        };
        let lead_branch = store
            .session_status_for(Some(parent_id), cx)
            .and_then(|status| status.git_branch.clone())
            .or_else(|| {
                parent
                    .and_then(|parent| parent.worktree.as_ref())
                    .map(|worktree| worktree.branch.clone())
            });
        let running_activity = |id: Option<&str>, execution: AgentExecution| {
            store.latest_activity(id?).filter(|_| execution.running())
        };
        let status = store.session_status_for(Some(parent_id), cx);
        let stops = status
            .and_then(|status| status.background_control)
            .is_some_and(|control| control.stop.stops());
        let stop_task = |item: &str| {
            status?
                .background_tasks
                .iter()
                .find(|row| {
                    stops
                        && row.listed
                        && !row.ended
                        && row.stopping_since.is_none()
                        && row.task.item_id.as_deref() == Some(item)
                })
                .map(|row| row.task.id.clone())
        };
        struct NativeRowInput<'a> {
            item_id: &'a str,
            agent_type: &'a str,
            description: &'a str,
            status: ItemStatus,
            background: bool,
            preview: Option<&'a str>,
            model: Option<&'a str>,
            effort: Option<&'a str>,
            started_at: Option<u64>,
            ended_at: Option<u64>,
            progress: Option<&'a agent::SubagentProgress>,
        }
        let mirrors = Mirrors::of(store, parent_id);
        let mut native = Vec::new();
        let mut settled_native = Vec::new();
        let mut seen_native = std::collections::HashSet::new();
        let provider = parent.map(|parent| parent.provider);
        let profile_id = parent.and_then(|parent| parent.profile_id.clone());
        let mut push_native = |sub: NativeRowInput<'_>| {
            if !seen_native.insert(sub.item_id.to_owned()) {
                return;
            }
            let mirror = mirrors.thread(sub.item_id);
            let execution = match sub.status {
                ItemStatus::InProgress if sub.background => AgentExecution::Background,
                ItemStatus::InProgress => AgentExecution::Working,
                ItemStatus::Completed => AgentExecution::Finished,
                ItemStatus::Interrupted => AgentExecution::Interrupted,
                ItemStatus::Failed | ItemStatus::Declined => AgentExecution::Failed,
            };
            let progress = sub.progress.filter(|_| execution.running());
            let group = if mirror.is_some_and(|meta| meta.is_settled()) {
                &mut settled_native
            } else {
                &mut native
            };
            let asking = mirrors
                .attention(sub.item_id)
                .or_else(|| attention(mirror.map(|meta| meta.id.as_str())));
            group.push(AgentRow {
                key: sub.item_id.to_owned(),
                title: Some(compact(sub.description))
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| sub.agent_type.to_owned()),
                provider,
                profile_id: profile_id.clone(),
                model: sub.model.map(str::to_owned),
                effort: sub.effort.map(str::to_owned),
                execution: Some(execution),
                state: SubThreadState::of_item(sub.status, sub.background, asking),
                branch: None,
                archived: false,
                activity: running_activity(mirror.map(|meta| meta.id.as_str()), execution)
                    .or_else(|| progress.and_then(progress_activity)),
                preview: sub.preview.map(compact).filter(|s| !s.is_empty()),
                open: mirror.map(|meta| meta.id.clone()),
                agent: None,
                stop_task: execution
                    .running()
                    .then(|| stop_task(sub.item_id))
                    .flatten(),
                managed_by: provider.map(|provider| provider.display_name()),
                agent_type: Some(sub.agent_type.to_owned()),
                started_at: sub.started_at,
                ended_at: sub.ended_at.filter(|_| !execution.running()),
                machine: None,
                note: None,
                elsewhere: None,
                remote: None,
                reused: false,
                progress: progress.cloned(),
            });
        };
        if let Some(status) = status {
            for sub in status
                .native_subagents
                .iter()
                .filter(|sub| sub.run.is_none())
            {
                push_native(NativeRowInput {
                    item_id: &sub.item_id,
                    agent_type: &sub.agent_type,
                    description: &sub.description,
                    status: sub.status,
                    background: sub.background,
                    preview: sub.preview.as_deref(),
                    model: sub.model.as_deref(),
                    effort: sub.effort.as_deref(),
                    started_at: sub.started_at,
                    ended_at: sub.ended_at,
                    progress: sub.progress.as_ref(),
                });
            }
        }
        store.with_entries_for(
            Some(parent_id),
            |timeline| {
                for entry in &timeline.entries {
                    let EntryContent::Item(ItemContent::Subagent {
                        agent_type,
                        description,
                        status,
                        summary,
                        model,
                        effort,
                        ..
                    }) = &entry.content
                    else {
                        continue;
                    };
                    push_native(NativeRowInput {
                        item_id: &entry.id,
                        agent_type,
                        description,
                        status: *status,
                        background: entry.background,
                        preview: summary.as_deref(),
                        model: model.as_deref(),
                        effort: effort.as_deref(),
                        started_at: entry.ts,
                        ended_at: entry.finished_ts,
                        progress: None,
                    });
                }
            },
            cx,
        );
        native.reverse();
        native.sort_by_key(|row| !row.execution.is_some_and(AgentExecution::running));
        settled_native.reverse();
        let runs = status
            .into_iter()
            .flat_map(|status| {
                store
                    .with_entries_for(
                        Some(parent_id),
                        |timeline| Run::listed(status, Some(timeline), &mirrors),
                        cx,
                    )
                    .unwrap_or_else(|| Run::listed(status, None, &mirrors))
            })
            .map(|run| {
                let stop_task = run.live.then(|| stop_task(&run.key)).flatten();
                run_group(run, stop_task, provider, profile_id.as_deref())
            })
            .collect();

        let mut dispatched: Vec<_> = live
            .iter()
            .chain(store.archived_sessions())
            .filter(|meta| {
                meta.is_dispatched() && meta.parent_session_id.as_deref() == Some(parent_id)
            })
            .collect();
        dispatched.sort_by_key(|meta| std::cmp::Reverse(meta.created_at));
        let mut agents = Self {
            runs,
            native,
            harness: provider.map(|provider| provider.display_name()),
            ..Self::default()
        };
        for meta in dispatched {
            let archived = meta.archived_at.is_some();
            let status = (!archived).then(|| store.agent_status(&meta.id)).flatten();
            let (execution, delivery) = match status {
                Some(status) => (Some(status.execution), status.delivery),
                None => (None, AgentDelivery::of(meta, AgentExecution::Working)),
            };
            let asking = (!archived)
                .then(|| attention(Some(meta.id.as_str())))
                .flatten();
            let row = AgentRow {
                key: meta.id.clone(),
                title: meta.title.clone(),
                provider: Some(meta.provider),
                profile_id: meta.profile_id.clone(),
                model: meta.model.clone(),
                effort: None,
                execution,
                state: SubThreadState::of(status.as_ref(), Some(meta), asking, false, true),
                branch: meta
                    .worktree
                    .as_ref()
                    .map(|worktree| worktree.branch.clone())
                    .filter(|branch| lead_branch.as_ref() != Some(branch)),
                archived,
                activity: status
                    .and_then(|status| running_activity(Some(meta.id.as_str()), status.execution)),
                preview: None,
                open: Some(meta.id.clone()),
                agent: Some(meta.id.clone()),
                stop_task: None,
                managed_by: None,
                agent_type: None,
                started_at: status.and_then(|status| status.run_started_at),
                ended_at: status.and_then(|status| status.run_completed_at),
                machine: None,
                note: None,
                elsewhere: None,
                remote: None,
                reused: false,
                progress: None,
            };
            agents.push(delivery, row);
        }
        for child in parent
            .into_iter()
            .flat_map(|parent| parent.remote_children.iter().rev())
            .filter(|child| child.subagent)
        {
            let (delivery, row) = remote_row(child, store.may_operate(), cx);
            agents.push(delivery, row);
        }
        agents.settled.extend(settled_native);
        agents
    }

    fn push(&mut self, delivery: AgentDelivery, row: AgentRow) {
        match delivery {
            AgentDelivery::AwaitingSettle => self.needs_settle.push(row),
            AgentDelivery::Running => self.running.push(row),
            AgentDelivery::NotDelivered => self.done.push(row),
            AgentDelivery::Settled => self.settled.push(row),
        }
    }

    pub(crate) fn with_results(
        mut self,
        store: &WorkspaceStore,
        parent_id: &str,
        cx: &App,
    ) -> Self {
        let mut ended = std::collections::HashMap::new();
        let mut asked = std::collections::HashMap::new();
        store.with_entries_for(
            Some(parent_id),
            |timeline| {
                for entry in &timeline.entries {
                    let Some(HostNotice::Orchestrate(callbacks)) =
                        crate::chat::model::user_notice(&entry.content)
                    else {
                        continue;
                    };
                    for callback in callbacks.into_iter().filter(|c| c.machine.is_none()) {
                        let said = match callback.event {
                            CallbackEvent::Ended(_) => callback.report().map(str::to_owned),
                            CallbackEvent::Approval | CallbackEvent::Question => {
                                callback.request_summary()
                            }
                        };
                        let Some(said) = said.filter(|said| !said.trim().is_empty()) else {
                            continue;
                        };
                        match callback.event {
                            CallbackEvent::Ended(_) => ended.insert(callback.child_id, said),
                            _ => asked.insert(callback.child_id, said),
                        };
                    }
                }
            },
            cx,
        );
        for row in self
            .needs_settle
            .iter_mut()
            .chain(&mut self.running)
            .chain(&mut self.done)
            .chain(&mut self.settled)
            .filter(|row| row.agent.is_some())
        {
            row.preview = match row.state {
                SubThreadState::NeedsApproval | SubThreadState::Asking => {
                    asked.get(&row.key).map(|said| compact(said))
                }
                state if state.running() => None,
                _ => ended
                    .get(&row.key)
                    .and_then(|said| said.lines().map(str::trim).find(|line| !line.is_empty()))
                    .map(str::to_owned),
            };
        }
        self
    }

    fn threads(&self) -> impl Iterator<Item = &AgentRow> {
        self.needs_settle
            .iter()
            .chain(&self.running)
            .chain(&self.done)
            .chain(&self.native)
    }

    fn listed(&self) -> impl Iterator<Item = &AgentRow> {
        self.needs_settle
            .iter()
            .chain(&self.running)
            .chain(&self.done)
            .chain(self.runs.iter().flat_map(RunGroup::rows))
            .chain(&self.native)
    }

    fn any_running(&self) -> bool {
        self.runs.iter().any(|run| run.head.live) || self.listed().any(|row| row.state.running())
    }

    pub(crate) fn is_empty(&self) -> bool {
        !self.any_listed() && self.settled.is_empty()
    }

    pub(crate) fn any_listed(&self) -> bool {
        !self.runs.is_empty() || self.count() > 0
    }

    pub(crate) fn count(&self) -> usize {
        self.listed().count()
    }

    pub(crate) fn native_only(&self) -> bool {
        !(self.native.is_empty() && self.runs.is_empty())
            && self.needs_settle.is_empty()
            && self.running.is_empty()
            && self.done.is_empty()
    }

    pub(crate) fn cue(&self, cx: &App) -> Option<Hsla> {
        let needs_you = self.listed().any(|row| {
            matches!(
                row.state,
                SubThreadState::NeedsApproval | SubThreadState::Asking
            )
        });
        if needs_you {
            return Some(StatusTone::Warning.mark(cx));
        }
        if self.any_running() {
            return Some(StatusTone::Info.mark(cx));
        }
        let tones: Vec<StatusTone> = self
            .runs
            .iter()
            .map(|run| run.head.state)
            .chain(self.threads().map(|row| row.state))
            .filter_map(SubThreadState::tone)
            .collect();
        [StatusTone::Danger, StatusTone::Warning]
            .into_iter()
            .find(|tone| tones.contains(tone))
            .map(|tone| tone.mark(cx))
    }

    pub(crate) fn lines(&self) -> Vec<AgentLine> {
        self.threads().map(AgentRow::line).collect()
    }

    pub(crate) fn grouped(&self, folds: &RunFolds) -> Vec<Listed<AgentLine>> {
        let line = |row: &AgentRow, depth| Listed::Agent(row.line(), depth);
        let mut lines: Vec<_> = self
            .needs_settle
            .iter()
            .chain(&self.running)
            .chain(&self.done)
            .map(|row| line(row, 0))
            .collect();
        self.list_native(folds, &mut lines, line);
        lines
    }

    fn list_native<T>(
        &self,
        folds: &RunFolds,
        into: &mut Vec<Listed<T>>,
        row: impl Fn(&AgentRow, usize) -> Listed<T>,
    ) {
        for live in [true, false] {
            for run in self.runs.iter().filter(|run| run.head.live == live) {
                let open = folds.open(&run.head);
                into.push(Listed::Run(run.head.clone(), open));
                for (phase, rows) in run.phases.iter().filter(|_| open) {
                    let open = phase.as_ref().is_none_or(|phase| folds.phase_open(phase));
                    let depth = 1 + usize::from(phase.is_some());
                    into.extend(phase.clone().map(|phase| Listed::Phase(phase, open)));
                    into.extend(
                        rows.iter()
                            .filter(|_| open)
                            .map(|member| row(member, depth)),
                    );
                }
            }
            into.extend(
                self.native
                    .iter()
                    .filter(|row| row.execution.is_some_and(AgentExecution::running) == live)
                    .map(|native| row(native, 0)),
            );
        }
    }

    pub(crate) fn running_runs(&self) -> impl Iterator<Item = String> {
        self.runs
            .iter()
            .filter(|run| run.head.live)
            .map(|run| run.head.title.clone())
    }

    pub(crate) fn summary(&self) -> Option<String> {
        let counts = SubThreadState::SUMMARY_ORDER
            .into_iter()
            .filter_map(|state| {
                let count = self.listed().filter(|row| row.state == state).count();
                (count > 0).then(|| {
                    ts!(
                        "summary_state",
                        count = count,
                        state = state.label().as_ref()
                    )
                })
            });
        let parts: Vec<String> = self.running_runs().chain(counts).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    pub(crate) fn title(&self, store: &WorkspaceStore, open: &str) -> String {
        self.heading(open)
            .map(|heading| heading.title)
            .or_else(|| store.thread_meta(open).map(|meta| meta.title.clone()))
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| ts!("untitled"))
    }

    pub(crate) fn heading(&self, open: &str) -> Option<AgentHeading> {
        self.listed()
            .chain(&self.settled)
            .find(|row| !row.reused && row.open.as_deref() == Some(open))
            .map(|row| AgentHeading {
                key: row.key.clone(),
                title: row.title.clone(),
                state: row.state,
            })
    }
}

fn remote_row(
    child: &tcode_core::control::RemoteChild,
    operate: bool,
    cx: &App,
) -> (AgentDelivery, AgentRow) {
    let machine = crate::machines::machine(&child.machine, cx);
    let standing = crate::machines::standing(child, &machine, cx);
    let there = machine
        .store
        .as_ref()
        .map(|store| store.read(cx))
        .filter(|_| machine.connected);
    let meta = there.and_then(|store| store.thread_meta(&child.thread_id));
    let execution = match standing {
        crate::machines::Standing::Execution(execution) => Some(execution),
        _ => None,
    };
    let delivery = match child.state {
        RemoteChildState::Running | RemoteChildState::Interrupted => AgentDelivery::Running,
        RemoteChildState::Reported | RemoteChildState::Failed
            if child.pending == Some(RemoteChildOp::Settle) =>
        {
            AgentDelivery::Settled
        }
        RemoteChildState::Reported | RemoteChildState::Failed => AgentDelivery::AwaitingSettle,
        RemoteChildState::Settled => AgentDelivery::Settled,
        RemoteChildState::Cancelled | RemoteChildState::MachineLeft => AgentDelivery::NotDelivered,
    };
    let attention = there.and_then(|store| {
        if store.pending_approval_for(&child.thread_id) {
            Some(Attention::Approval)
        } else if store.pending_user_input_for(&child.thread_id) {
            Some(Attention::Answer)
        } else {
            None
        }
    });
    let status = there.and_then(|store| store.agent_status(&child.thread_id));
    let notes = crate::machines::notes(child, standing, &machine, cx);
    let row = AgentRow {
        key: format!("{}@{}", child.thread_id, child.machine),
        title: meta
            .map(|meta| meta.title.clone())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| child.title.clone()),
        provider: meta.map(|meta| meta.provider),
        profile_id: None,
        model: meta.and_then(|meta| meta.model.clone()),
        effort: None,
        execution,
        state: SubThreadState::of_remote(child, standing, status.as_ref(), meta, attention),
        branch: meta
            .and_then(|meta| meta.worktree.as_ref())
            .map(|worktree| worktree.branch.clone()),
        archived: false,
        activity: there
            .filter(|_| execution.is_some_and(AgentExecution::running) && notes.is_empty())
            .and_then(|store| store.latest_activity(&child.thread_id)),
        preview: None,
        open: None,
        agent: None,
        stop_task: None,
        managed_by: None,
        agent_type: None,
        started_at: None,
        ended_at: None,
        machine: Some(machine.name.clone()),
        note: (!notes.is_empty()).then(|| notes.join(" · ")),
        elsewhere: Some((child.machine.clone(), child.thread_id.clone())),
        remote: operate.then(|| RemoteAgent {
            machine: child.machine.clone(),
            thread_id: child.thread_id.clone(),
            pending: child.pending,
            state: child.state,
        }),
        reused: false,
        progress: None,
    };
    (delivery, row)
}

fn run_group(
    run: Run,
    stop_task: Option<String>,
    provider: Option<ProviderKind>,
    profile_id: Option<&str>,
) -> RunGroup {
    let opens_whole = run.opens_whole();
    let head = RunHead {
        done: run.agents().filter(|agent| agent.ended()).count(),
        total: run.agents().count(),
        since: run.since(),
        ran: run.ran(),
        state: run.state,
        live: run.live,
        title: run.title,
        key: run.key,
        stop_task,
    };
    let phases = run
        .phases
        .into_iter()
        .map(|phase| {
            let caption = phase.head(&head.key, opens_whole);
            let rows = phase
                .agents
                .into_iter()
                .map(|agent| run_row(agent, provider, profile_id))
                .collect();
            (caption, rows)
        })
        .collect();
    RunGroup { head, phases }
}

fn run_row(agent: RunAgent, provider: Option<ProviderKind>, profile_id: Option<&str>) -> AgentRow {
    let execution = match agent.state {
        SubThreadState::Queued => None,
        state if state.running() => Some(AgentExecution::Working),
        SubThreadState::Completed => Some(AgentExecution::Finished),
        SubThreadState::Interrupted => Some(AgentExecution::Interrupted),
        _ => Some(AgentExecution::Failed),
    };
    AgentRow {
        key: agent.key,
        title: agent.label,
        provider,
        profile_id: profile_id.map(str::to_owned),
        model: agent.model,
        effort: agent.effort,
        execution,
        state: agent.state,
        branch: None,
        archived: false,
        activity: agent.activity,
        preview: if agent.reused {
            Some(tr_s!("workflow.reused"))
        } else {
            agent.said
        },
        open: agent.open,
        agent: None,
        stop_task: None,
        managed_by: provider.map(|provider| provider.display_name()),
        agent_type: Some(agent.agent_type),
        started_at: agent.started_at,
        ended_at: agent.ended_at,
        machine: None,
        note: None,
        elsewhere: None,
        remote: None,
        reused: agent.reused,
        progress: None,
    }
}

pub(crate) struct AgentHeading {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) state: SubThreadState,
}

pub(crate) fn activity_line(
    surface: &str,
    key: &str,
    activity: Option<LatestActivity>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let id = format!("{surface}-activity-{key}");
    crate::motion::shown(SharedString::from(id.clone()), activity, window, cx).map(|shown| {
        let text = crate::motion::cross_fade_part(
            ss!("{surface}-activity-text-{key}"),
            shown.value.clone(),
            window,
            cx,
            |activity: &LatestActivity, _, _| {
                div()
                    .w_full()
                    .overflow_hidden()
                    .child(fade_text(activity_label(activity)))
                    .into_any_element()
            },
        );
        shown.fold(
            div()
                .dbg(id)
                .w_full()
                .pt_0p5()
                .text_secondary(false, cx)
                .muted_fg(cx)
                .child(text)
                .into_any_element(),
        )
    })
}

fn progress_label(progress: &agent::SubagentProgress) -> String {
    let tools = crate::i18n::counted(
        "agents.tool_uses_one",
        "agents.tool_uses",
        progress.tool_uses as usize,
    );
    let tokens = t!(
        "tokens",
        count = crate::context_meter::format_tokens(Some(progress.tokens))
    );
    format!("{tools} · {tokens}")
}

fn progress_activity(progress: &agent::SubagentProgress) -> Option<LatestActivity> {
    let summary = progress
        .summary
        .as_ref()
        .map(|summary| LatestActivity::Other {
            kind: compact(summary),
            summary: None,
        });
    summary.or_else(|| {
        Some(LatestActivity::Tool {
            name: progress.last_tool.clone()?,
            target: None,
        })
    })
}

pub(crate) fn activity_label(activity: &LatestActivity) -> String {
    let label = match activity {
        LatestActivity::Thinking => t!("activity_thinking"),
        LatestActivity::Writing => t!("activity_writing"),
        LatestActivity::Command { text } => {
            t!("activity_command", command = text.as_str())
        }
        LatestActivity::Edit { path } => {
            t!("activity_edit", path = path.as_deref().unwrap_or_default())
        }
        LatestActivity::Read { path } => t!("activity_read", path = path.as_str()),
        LatestActivity::WebSearch { query } => {
            t!("activity_search", query = query.as_str())
        }
        LatestActivity::Tool { name, target } => {
            let tool = crate::chat::tools::subject(agent::ToolName::parse(name));
            match target {
                Some(target) => t!(
                    "activity_tool_target",
                    tool = tool.as_str(),
                    target = target.as_str()
                ),
                None => t!("activity_tool", tool = tool.as_str()),
            }
        }
        LatestActivity::Subagent { description } => {
            t!("activity_subagent", description = description.as_str())
        }
        LatestActivity::Other { kind, summary } => {
            return match summary {
                Some(summary) => format!("{kind} · {summary}"),
                None => kind.clone(),
            };
        }
    };
    label.trim_end().to_owned()
}

#[derive(Clone, PartialEq)]
pub(crate) struct AgentLine {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) state: SubThreadState,
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) progress: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) activity: Option<LatestActivity>,
    pub(crate) preview: Option<String>,
    pub(crate) running_since: Option<u64>,
    pub(crate) elapsed: Option<String>,
    pub(crate) open: Option<String>,
    pub(crate) elsewhere: Option<(String, String)>,
    pub(crate) settle: Option<Settle>,
}

/// One line of the agents list. An agent carries its depth: 0 outside a
/// workflow run, 1 in a run without phases, 2 under a phase of a run.
#[derive(Clone, PartialEq)]
pub(crate) enum Listed<T> {
    Agent(T, usize),
    Run(RunHead, bool),
    Phase(PhaseHead, bool),
}

impl<T> Listed<T> {
    /// How far the line sits in under the line that holds it.
    pub(crate) fn indent(&self) -> Pixels {
        let depth = match self {
            Listed::Agent(_, depth) => *depth,
            Listed::Run(..) => 0,
            Listed::Phase(..) => 1,
        };
        px(depth as f32 * LISTED_STEP)
    }
}

/// The indent of one level of a workflow run: a chevron and its gap.
const LISTED_STEP: f32 = 16.;

pub(crate) fn phase_line(
    surface: &str,
    line: gpui::Div,
    phase: &PhaseHead,
    open: bool,
    toggle: impl Fn(&mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let id = ss!("{surface}-phase-{}", phase.key);
    let radius = material::radius_card(cx);
    let started = phase.started();
    let line = kids!(
        line.relative()
            .full_min()
            .gap_1p5()
            .items_center()
            .text_caption(cx),
        if started && !crate::window_seam::is_mobile(cx) => material::row_hover(radius, cx),
        crate::widgets::Chevron::new(ss!("{id}-chevron"), open)
            .when(!started, |chevron| chevron.invisible()),
        div()
            .grow_min()
            .overflow_hidden()
            .child(fade_text(phase.title.clone())),
        phase.counts(cx)
    );
    if !started {
        return line.into_any_element();
    }
    material::accessible_clickable(
        line,
        id.clone(),
        gpui::Role::Button,
        phase.title.clone(),
        cx,
    )
    .aria_expanded(open)
    .dbg(id.to_string())
    .rounded(radius)
    .cursor_pointer()
    .on_click(move |_, _, cx| toggle(cx))
    .into_any_element()
}

fn panel_origin(id: String) -> SharedString {
    format!("agents-panel-{id}").into()
}

fn compact(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn open_agent(
    store: &Entity<WorkspaceStore>,
    id: String,
    host: Option<Entity<ChatView>>,
    origin: Option<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    store.update(cx, |store, _| {
        if store
            .archived_sessions()
            .iter()
            .any(|meta| meta.id == id && meta.archived_at.is_some())
        {
            store.unarchive_session(id.clone());
        }
    });
    let thread = store.read(cx).thread_key(&id);
    let host = host.filter(|_| !crate::shell::shown_in_pane(&thread, cx));
    match host {
        Some(host) => {
            if host.read(cx).panel_lies_over(cx)
                && let Some(lead) = host.read(cx).session_id().map(str::to_owned)
            {
                store.update(cx, |store, cx| store.close_right_panel_for(Some(&lead), cx));
            }
            host.update(cx, |chat, cx| chat.open_side(id, origin, window, cx));
        }
        None => crate::shell::open_agent_page(store, id, window, cx),
    }
}

pub(crate) fn back_to_lead(
    store: &Entity<WorkspaceStore>,
    lead: String,
    agent: Option<String>,
    cx: &mut App,
) {
    store.update(cx, |store, cx| store.show_thread_replacing(lead, agent, cx));
}

fn confirm_cancel(window: &mut Window, cx: &mut App, cancel: impl Fn(&mut App) + 'static) {
    window.confirm_dialog(
        cx,
        ConfirmSpec::new(
            t!("cancel_title"),
            t!("cancel_description"),
            t!("cancel"),
            move |_, cx| {
                cancel(cx);
                true
            },
        )
        .danger()
        .cancel_text(t!("cancel_keep")),
    );
}

pub(crate) fn status_mark(
    clock: crate::motion::Clock<'_>,
    key: &str,
    state: Option<SubThreadState>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let working = matches!(
        state,
        Some(SubThreadState::Starting | SubThreadState::Working | SubThreadState::Background)
    );
    let color = clock.transition(
        ss!("agent-status-color-{key}"),
        state
            .filter(|_| !working)
            .map_or(cx.theme().muted_foreground, |state| state.dot(cx)),
        &crate::motion::Curve::STEP,
        window,
        cx,
    );
    clock.cross_fade_part(
        ss!("agent-status-{key}"),
        working,
        &crate::motion::Curve::STEP,
        window,
        cx,
        move |working, _, cx| {
            if *working {
                Spinner::new()
                    .color(StatusTone::Info.foreground(cx))
                    .into_any_element()
            } else {
                crate::material::status_dot(color).into_any_element()
            }
        },
    )
}

pub struct AgentsPanel {
    store: Entity<WorkspaceStore>,
    session_id: Option<String>,
    shown: bool,
    settled_expanded: bool,
    run_folds: RunFolds,
    hover: crate::motion::ListHover,
    sheet: Option<WeakEntity<PopoverState>>,
    left: Rc<RefCell<crate::scroll::LeftRows<Entry>>>,
    focus: Rc<RefCell<ActionFocus>>,
    machines: crate::machines::Followed,
    _subscriptions: Vec<Subscription>,
}

impl AgentsPanel {
    pub(crate) fn new(
        store: Entity<WorkspaceStore>,
        session_id: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![cx.on_release(|this, cx| {
            if this.shown {
                this.store
                    .update(cx, |store, _| store.release_archived_sessions());
            }
        })];
        Self {
            store,
            session_id,
            shown: false,
            settled_expanded: false,
            run_folds: RunFolds::default(),
            hover: crate::motion::ListHover::new(crate::material::HOVER),
            sheet: None,
            left: Rc::new(RefCell::new(crate::scroll::LeftRows::over(STEP))),
            focus: Default::default(),
            machines: Default::default(),
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn set_session(&mut self, session_id: Option<String>, cx: &mut Context<Self>) {
        if self.session_id != session_id {
            self.session_id = session_id;
            cx.notify();
        }
    }

    pub(crate) fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if shown == self.shown {
            return;
        }
        self.shown = shown;
        self.store.update(cx, |store, cx| {
            if shown {
                store.hold_archived_sessions(cx);
            } else {
                store.release_archived_sessions();
            }
        });
    }

    pub(crate) fn in_sheet(&mut self, sheet: WeakEntity<PopoverState>) {
        self.sheet = Some(sheet);
    }

    fn on_open(&mut self, action: &AgentOpen, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sheet) = self.sheet.as_ref().and_then(WeakEntity::upgrade) {
            sheet.update(cx, |sheet, cx| sheet.dismiss(window, cx));
        }
        let host = self.session_id.as_deref().and_then(|lead| {
            crate::shell::side_host_for(&self.store.read(cx).thread_key(lead), cx)
        });
        open_agent(
            &self.store,
            action.0.clone(),
            host,
            Some(panel_origin(action.0.clone())),
            window,
            cx,
        );
    }

    fn on_stop(&mut self, action: &AgentStop, _: &mut Window, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, _| store.interrupt_session(action.0.clone()));
    }

    fn on_stop_background(
        &mut self,
        action: &AgentStopBackground,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lead) = self.session_id.clone() else {
            return;
        };
        self.store.update(cx, |store, _| {
            store.stop_background_task(lead, Some(action.0.clone()))
        });
    }

    fn on_settle(&mut self, action: &AgentSettle, _: &mut Window, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, _| store.settle_session(action.0.clone()));
    }

    fn on_cancel(&mut self, action: &AgentCancel, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let id = action.0.clone();
        confirm_cancel(window, cx, move |cx| {
            store.update(cx, |store, _| store.cancel_agent(id.clone()));
        });
    }

    fn on_remote_op(
        &mut self,
        action: &AgentRemoteOp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lead) = self.session_id.clone() else {
            return;
        };
        let store = self.store.clone();
        let action = action.clone();
        let cancel = action.op == RemoteChildOp::Cancel;
        let send = move |cx: &mut App| {
            store.update(cx, |store, _| {
                store.control_remote_child(
                    lead.clone(),
                    action.machine.clone(),
                    action.thread_id.clone(),
                    action.op,
                )
            });
        };
        if cancel {
            confirm_cancel(window, cx, send);
        } else {
            send(cx);
        }
    }

    fn row_actions(row: &AgentRow) -> Vec<(IconName, SharedString, Box<dyn Action>)> {
        let mut actions: Vec<(IconName, SharedString, Box<dyn Action>)> = Vec::new();
        if let Some(remote) = &row.remote {
            let op = |op| -> Box<dyn Action> {
                Box::new(AgentRemoteOp {
                    machine: remote.machine.clone(),
                    thread_id: remote.thread_id.clone(),
                    op,
                })
            };
            match remote.state {
                RemoteChildState::Running => {
                    if remote.offers(RemoteChildOp::Interrupt) {
                        actions.push((
                            IconName::Square,
                            t!("stop").into(),
                            op(RemoteChildOp::Interrupt),
                        ));
                    }
                }
                RemoteChildState::Interrupted => {}
                RemoteChildState::Reported | RemoteChildState::Failed => {
                    if remote.settles() {
                        actions.push((
                            IconName::CircleCheck,
                            t!("settle").into(),
                            op(RemoteChildOp::Settle),
                        ));
                    }
                }
                RemoteChildState::Cancelled
                | RemoteChildState::Settled
                | RemoteChildState::MachineLeft => return actions,
            }
            if remote.offers(RemoteChildOp::Cancel) {
                actions.push((
                    IconName::CircleX,
                    t!("cancel").into(),
                    op(RemoteChildOp::Cancel),
                ));
            }
            return actions;
        }
        if let Some(task) = row.stop_task.clone() {
            actions.push((
                IconName::Square,
                tr!("background.stop_task").into(),
                Box::new(AgentStopBackground(task)),
            ));
        }
        let Some(agent) = row.agent.clone().filter(|_| !row.archived) else {
            return actions;
        };
        if row.state.running() {
            actions.push((
                IconName::Square,
                t!("stop").into(),
                Box::new(AgentStop(agent.clone())),
            ));
        } else if row.state.settles() {
            actions.push((
                IconName::CircleCheck,
                t!("settle").into(),
                Box::new(AgentSettle(agent.clone())),
            ));
        } else {
            return actions;
        }
        actions.push((
            IconName::CircleX,
            t!("cancel").into(),
            Box::new(AgentCancel(agent)),
        ));
        actions
    }

    fn archived_badge(cx: &App) -> gpui::Div {
        let theme = cx.theme();
        material::semantic_chip(
            t!("archived"),
            gpui::transparent_black(),
            theme.muted_foreground,
            cx,
        )
        .rounded_full()
        .border_1()
        .border_color(theme.border)
    }

    fn render_empty(cx: &App) -> AnyElement {
        material::empty_state(
            Icon::new(IconName::Users),
            t!("empty_title"),
            String::new(),
            cx,
        )
        .into_any_element()
    }
}

#[derive(Clone)]
struct Entries {
    panel: WeakEntity<AgentsPanel>,
    store: Entity<WorkspaceStore>,
    session_id: Option<String>,
    hover: crate::motion::ListHover,
    focus: Rc<RefCell<ActionFocus>>,
    compact: bool,
}

#[derive(Default)]
struct ActionFocus(std::collections::HashMap<String, Vec<gpui::FocusHandle>>);

impl ActionFocus {
    fn handles(&mut self, key: &str, count: usize, cx: &mut App) -> Vec<gpui::FocusHandle> {
        let handles = self.0.entry(key.to_owned()).or_default();
        while handles.len() < count {
            handles.push(cx.focus_handle());
        }
        handles[..count].to_vec()
    }

    fn holds_keyboard(&self, key: &str, window: &Window) -> bool {
        window.last_input_was_keyboard()
            && self
                .0
                .get(key)
                .is_some_and(|handles| handles.iter().any(|handle| handle.is_focused(window)))
    }
}

impl Entries {
    fn render_entry(&self, entry: &Entry, window: &mut Window, cx: &mut App) -> AnyElement {
        let compact = self.compact;
        let inset = px(if compact {
            material::COMPACT_PAGE_INSET
        } else {
            material::CARD_INSET
        });
        let indent = match entry {
            Entry::Row(_, indent) | Entry::Phase(_, _, indent) => *indent,
            _ => px(0.),
        };
        let entry = match entry {
            Entry::SettleAll { disabled } => {
                let parent_id = self.session_id.clone();
                div()
                    .px(inset)
                    .py_2()
                    .dbg("agents-settle-all")
                    .child(
                        Button::new("agents-settle-all")
                            .w_full()
                            .outline_sm()
                            .label(t!("settle_all"))
                            .touch(compact)
                            .disabled(*disabled)
                            .on_click(clone_move!(store = self.store => move |_, _, cx| {
                                if let Some(id) = parent_id.clone() {
                                    store.update(cx, |store, _| store.settle_children(id));
                                }
                            })),
                    )
                    .into_any_element()
            }
            Entry::Summary(summary) => div()
                .px(inset)
                .py_2()
                .text_secondary(compact, cx)
                .dbg("agents-summary")
                .child(summary.clone())
                .into_any_element(),
            Entry::Row(row, _) => self.render_row(row, compact, window, cx),
            Entry::Run(run, open) => self.render_run(run, *open, compact, window, cx),
            Entry::Phase(phase, open, _) => {
                let open = *open;
                let line = h_flex()
                    .h(px(material::bar_height(material::Bar::Section, compact)))
                    .px(inset);
                let toggle = clone_move!(panel = self.panel, key = phase.key => move |cx: &mut App| {
                    panel
                        .update(cx, |this, cx| {
                            this.run_folds.set(key.clone(), !open);
                            cx.notify();
                        })
                        .ok();
                });
                phase_line("agent-run", line, phase, open, toggle, cx)
            }
            Entry::NativeCaption(provider) => material::list_caption(
                ts!(
                    "provider_subagents",
                    provider = provider.map_or_else(
                        || tr!("providers.harness.unnamed").into_owned(),
                        str::to_owned
                    )
                )
                .into(),
                compact,
                cx,
            )
            .into_any_element(),
            Entry::ReadOnly => div()
                .px(inset)
                .py_1()
                .text_secondary(compact, cx)
                .child(t!("readonly"))
                .into_any_element(),
            Entry::SettledHeader { count, expanded } => {
                let label: SharedString = ts!("settled_count", count = *count).into();
                gpui_base::Button::new("agents-settled")
                    .accessibility_label(label.clone())
                    .aria_expanded(*expanded)
                    .w_full()
                    .h(px(material::bar_height(material::Bar::Section, compact)))
                    .px(inset)
                    .flex()
                    .items_center()
                    .rounded(material::radius_card(cx))
                    .when(!crate::window_seam::is_mobile(cx), |header| {
                        header
                            .relative()
                            .child(material::row_hover(material::radius_card(cx), cx))
                    })
                    .on_click(clone_move!(panel = self.panel => move |_, _, cx| {
                        panel
                            .update(cx, |this, cx| {
                                this.settled_expanded = !this.settled_expanded;
                                cx.notify();
                            })
                            .ok();
                    }))
                    .child(kids!(
                        h_flex().w_full().gap_1p5().items_center().text_caption(cx),
                        crate::widgets::Chevron::new("agents-settled-chevron", *expanded,),
                        fade_text(label)
                    ))
                    .into_any_element()
            }
        };
        div()
            .w_full()
            .pl(indent)
            .pb_0p5()
            .child(entry)
            .into_any_element()
    }

    fn render_run(
        &self,
        run: &RunHead,
        open: bool,
        compact: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let key = &run.key;
        let stop = run
            .stop_task
            .clone()
            .filter(|_| !self.store.read(cx).view_only())
            .map(|task| {
                let label = tr!("background.stop_task");
                Button::new_dbg(ss!("agent-run-stop-{key}"))
                    .ghost_xs()
                    .touch(compact)
                    .icon(Icon::new(IconName::Square).muted_fg(cx))
                    .aria_label(label.clone())
                    .tooltip(label)
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        window.dispatch_action(Box::new(AgentStopBackground(task.clone())), cx);
                    })
            });
        let elapsed = crate::workflow_run::elapsed(
            ss!("agent-run-elapsed-{key}"),
            run.since,
            run.ran,
            &self.store,
            cx,
        );
        let title = kids!(
            h_flex()
                .full_min()
                .gap_1p5()
                .items_center()
                .text_body(compact, cx),
            crate::widgets::Chevron::new(ss!("agent-run-chevron-{key}"), open)
                .text_color(cx.theme().muted_foreground),
            div()
                .grow_min()
                .overflow_hidden()
                .fg(cx)
                .font_medium()
                .child(fade_text(run.title.clone())),
            ..elapsed.map(|elapsed| div()
                .flex_none()
                .whitespace_nowrap()
                .text_secondary(compact, cx)
                .child(elapsed)),
            ..stop
        );
        let state = crate::motion::cross_fade_part(
            ss!("agent-run-state-{key}"),
            run.state,
            window,
            cx,
            |state, _, cx| div().flex_none().child(state.chip(cx)).into_any_element(),
        );
        let progress = kids!(
            h_flex()
                .full_min()
                .gap_1p5()
                .pt_0p5()
                .items_center()
                .text_secondary(compact, cx),
            state,
            format!("{} / {}", run.done, run.total)
        );
        let label = format!("{}, {}", run.title, run.state.label());
        kids!(
            material::panel_row(ss!("agent-run-{key}"), label.into(), compact, cx),
            kids!(v_flex().grow_min(), title, progress)
        )
        .aria_expanded(open)
        .dbg(format!("agent-run-{key}"))
        .cursor_pointer()
        .on_click(clone_move!(panel = self.panel, key => move |_, _, cx| {
            panel
                .update(cx, |this, cx| {
                    this.run_folds.set(key.clone(), !open);
                    cx.notify();
                })
                .ok();
        }))
        .into_any_element()
    }

    fn render_row(
        &self,
        row: &AgentRow,
        compact: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let group = ss!("agent-row-{}", row.key);
        let title = if row.title.trim().is_empty() {
            ts!("untitled")
        } else {
            row.title.clone()
        };
        let actions = if self.store.read(cx).view_only() {
            Vec::new()
        } else {
            AgentsPanel::row_actions(row)
        };
        let coarse = crate::window_seam::is_mobile(cx);
        let inline_actions = !compact && !actions.is_empty();
        let elapsed = match row.started_at.filter(|_| row.clock_runs()) {
            Some(started) => Some(
                crate::widgets::clock::Clock::since(
                    ss!("agent-elapsed-{}", row.key),
                    self.store.read(cx).host_moment_here(started),
                    |elapsed| crate::chat::format_elapsed_seconds(elapsed).into(),
                )
                .into_any_element(),
            ),
            None => row.elapsed().map(IntoElement::into_any_element),
        }
        .filter(|_| !(inline_actions && coarse));
        let focus = self.focus.borrow_mut().handles(&row.key, actions.len(), cx);
        let keyboard = self.focus.borrow().holds_keyboard(&row.key, window);
        let reveal = if inline_actions && !coarse {
            let focused = crate::motion::step(
                (group.clone(), "action-focus-reveal"),
                if keyboard { 1f32 } else { 0. },
                window,
                cx,
            );
            self.hover.reveal(&row.key, window, cx).max(focused)
        } else {
            0.
        };
        let trailing = (inline_actions || elapsed.is_some()).then(|| {
            let cluster_width =
                actions.len() as f32 * 20. + actions.len().saturating_sub(1) as f32 * 2.;
            div()
                .relative()
                .flex_none()
                .h(px(20.))
                .when(inline_actions, |slot| slot.min_w(px(cluster_width)))
                .when_some(elapsed, |slot, elapsed| {
                    slot.child(
                        h_flex()
                            .h_full()
                            .justify_end()
                            .items_center()
                            .whitespace_nowrap()
                            .text_secondary(compact, cx)
                            .when(inline_actions, |time| time.opacity(1. - reveal))
                            .child(elapsed),
                    )
                })
                .child_if(inline_actions, || {
                    h_flex()
                        .absolute()
                        .right_0()
                        .top_0()
                        .gap_0p5()
                        .when(!coarse, |cluster| cluster.opacity(reveal))
                        .children(actions.iter().enumerate().map(
                            |(index, (icon, label, action))| {
                                let action = action.boxed_clone();
                                Button::new(ss!("agent-action-{}-{index}", row.key))
                                    .ghost_xs()
                                    .icon(Icon::new(icon.clone()).text_color(muted))
                                    .aria_label(label.clone())
                                    .tooltip(label.clone())
                                    .track_focus(&focus[index])
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        window.dispatch_action(action.boxed_clone(), cx);
                                    })
                            },
                        ))
                })
        });
        let line_one = kids!(
            h_flex().full_min().items_center().text_body(compact, cx),
            status_mark(
                crate::motion::Clock::Element,
                &row.key,
                Some(row.state),
                window,
                cx
            ),
            div()
                .grow_min()
                .pl_2()
                .overflow_hidden()
                .text_color(cx.theme().foreground)
                .font_medium()
                .child(fade_text(title.clone())),
            ..row.archived.then(|| div()
                .flex_none()
                .pl_2()
                .child(AgentsPanel::archived_badge(cx))),
            ..trailing.map(|trailing| div().pl_2().child(trailing))
        );
        let line_two = h_flex()
            .full_min()
            .gap_1()
            .items_center()
            .text_secondary(compact, cx)
            .when_some(row.provider, |line, provider| {
                line.child(
                    crate::provider_card::profile_glyph(
                        self.store.read(cx),
                        provider,
                        row.profile_id.as_deref(),
                    )
                    .flex_none(),
                )
            })
            .child(fade_box(row.detail()))
            .child(crate::motion::cross_fade_part(
                ss!("agent-state-{}", row.key),
                row.state,
                window,
                cx,
                |state, _, cx| div().flex_none().child(state.chip(cx)).into_any_element(),
            ));
        let activity = activity_line("agent", &row.key, row.activity.clone(), window, cx);
        let note = row.note.clone().map(|note| {
            let key = row.key.clone();
            div()
                .dbg(format!("agent-note-{key}"))
                .w_full()
                .pt_0p5()
                .text_secondary(false, cx)
                .text_color(muted)
                .child(fade_text(note))
        });
        let failed = row.state == SubThreadState::Failed;
        let preview =
            crate::motion::shown(ss!("agent-preview-{}", row.key), row.result(), window, cx).map(
                |shown| {
                    shown.fold(
                        div().w_full().pt_0p5().child(
                            div()
                                .w_full()
                                .text_secondary(false, cx)
                                .line_clamp(2)
                                .overflow_hidden()
                                .text_color(if failed {
                                    cx.theme().danger_foreground
                                } else {
                                    muted
                                })
                                .child(fade_text(shown.value.clone())),
                        ),
                    )
                },
            );
        let content = kids!(
            v_flex().grow_min(),
            line_one,
            line_two.pt_0p5(),
            ..activity,
            ..note,
            ..preview
        );
        let label = SharedString::from(title);
        let open = row.open.clone();
        let readonly = row.managed_by.and(row.agent_type.clone());
        let base = kids!(
            material::panel_row(ss!("agent-{}", row.key), label, compact, cx),
            self.hover.hitbox(row.key.clone()),
            content
        )
        .when(compact && !actions.is_empty(), |row_el| {
            let actions: Vec<_> = row
                .open
                .iter()
                .map(|id| {
                    (
                        SharedString::from(ts!("open")),
                        Box::new(AgentOpen(id.clone())) as Box<dyn Action>,
                    )
                })
                .chain(
                    actions
                        .iter()
                        .map(|(_, label, action)| (label.clone(), action.boxed_clone())),
                )
                .collect();
            row_el.child(
                material::toolbar_icon_button(
                    ss!("agent-more-{}", row.key),
                    IconName::Ellipsis,
                    tr!("mobile.more_actions"),
                    true,
                )
                .dropdown_menu(move |menu, _, _| {
                    actions.iter().fold(menu, |menu, (label, action)| {
                        menu.menu_boxed(label.clone(), action.boxed_clone())
                    })
                }),
            )
        });
        let origins = self
            .session_id
            .as_deref()
            .and_then(|lead| crate::shell::side_host_for(&self.store.read(cx).thread_key(lead), cx))
            .map(|chat| chat.read(cx).side_origins().clone());
        let origin = open.clone().map(panel_origin);
        let row_el = base
            .group(group)
            .debug_selector(clone_move!(key = row.key => move || format!("agent-row-{key}")))
            .when_some(open, |row_el, id| {
                row_el.cursor_pointer().on_click(move |_, window, cx| {
                    window.dispatch_action(Box::new(AgentOpen(id.clone())), cx);
                })
            })
            .when_some(row.elsewhere.clone(), |row_el, (machine, thread)| {
                row_el.cursor_pointer().on_click(move |_, window, cx| {
                    crate::machines::open_thread(&machine, &thread, None, window, cx);
                })
            })
            .when_some(readonly, |row_el, text| row_el.with_text_tooltip(text))
            .into_any_element();
        match (origins, origin) {
            (Some(origins), Some(origin)) => origins
                .mark(origin, material::radius_card(cx), row_el)
                .into_any_element(),
            _ => row_el,
        }
    }
}

impl Render for AgentsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let machines: Vec<String> = self
            .session_id
            .as_deref()
            .and_then(|id| self.store.read(cx).thread_meta(id))
            .map(|meta| {
                meta.remote_children
                    .iter()
                    .map(|child| child.machine.clone())
                    .collect()
            })
            .unwrap_or_default();
        let mut followed = std::mem::take(&mut self.machines);
        followed.follow(machines, |_, cx| cx.notify(), cx);
        self.machines = followed;
        let agents = {
            let store = self.store.read(cx);
            self.session_id
                .as_deref()
                .map(|id| Agents::of(store, id, cx).with_results(store, id, cx))
                .unwrap_or_default()
        };
        let root = crate::on_actions!(
            v_flex().id("agents-panel").size_full().min_w_0(),
            cx =>
            Self::on_open,
            Self::on_stop,
            Self::on_stop_background,
            Self::on_settle,
            Self::on_cancel,
            Self::on_remote_op,
        );
        let body = crate::motion::CrossFade::binary(
            "agents-empty-or-list",
            !agents.is_empty(),
            window,
            cx,
        )
        .column()
        .span()
        .render_pair(
            window,
            cx,
            |_, cx| Self::render_empty(cx),
            |window, cx| self.render_list(&agents, compact, window, cx),
        )
        .grow_min_h()
        .w_full();
        root.child(body)
    }
}

#[derive(Clone)]
enum Entry {
    SettleAll { disabled: bool },
    Summary(String),
    Row(Box<AgentRow>, Pixels),
    NativeCaption(Option<&'static str>),
    ReadOnly,
    SettledHeader { count: usize, expanded: bool },
    Run(RunHead, bool),
    Phase(PhaseHead, bool, Pixels),
}

impl AgentsPanel {
    fn render_list(
        &mut self,
        agents: &Agents,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut entries: Vec<(SharedString, Entry)> = vec![(
            "settle-all".into(),
            Entry::SettleAll {
                disabled: agents.needs_settle.is_empty(),
            },
        )];
        if let Some(summary) = agents.summary() {
            entries.push(("summary".into(), Entry::Summary(summary)));
        }
        let row = |row: &AgentRow, indent| {
            (
                ss!("row-{}", row.key),
                Entry::Row(Box::new(row.clone()), indent),
            )
        };
        entries.extend(
            agents
                .needs_settle
                .iter()
                .chain(&agents.running)
                .chain(&agents.done)
                .map(|member| row(member, px(0.))),
        );
        if !(agents.native.is_empty() && agents.runs.is_empty()) {
            let harness = agents.harness;
            entries.push(("native-caption".into(), Entry::NativeCaption(harness)));
            let mut native = Vec::new();
            agents.list_native(&self.run_folds, &mut native, |row, depth| {
                Listed::Agent(row.clone(), depth)
            });
            entries.extend(native.into_iter().map(|listed| {
                let indent = listed.indent();
                match listed {
                    Listed::Agent(member, _) => row(&member, indent),
                    Listed::Run(run, open) => (ss!("run-{}", run.key), Entry::Run(run, open)),
                    Listed::Phase(phase, open) => (
                        ss!("phase-{}", phase.key),
                        Entry::Phase(phase, open, indent),
                    ),
                }
            }));
            if harness.is_some() {
                entries.push(("native-readonly".into(), Entry::ReadOnly));
            }
        }
        if !agents.settled.is_empty() {
            let expanded = self.settled_expanded;
            entries.push((
                "settled-header".into(),
                Entry::SettledHeader {
                    count: agents.settled.len(),
                    expanded,
                },
            ));
            if expanded {
                entries.extend(agents.settled.iter().map(|member| row(member, px(0.))));
            }
        }
        let keys: Rc<[u64]> = entries
            .iter()
            .map(|(key, _)| crate::scroll::row_key(key))
            .collect();
        let entries: Rc<[Entry]> = entries.into_iter().map(|(_, entry)| entry).collect();
        let listed: std::collections::HashSet<&str> = entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Row(row, _) => Some(row.key.as_str()),
                _ => None,
            })
            .collect();
        let mut focus = self.focus.borrow_mut();
        focus.0.retain(|key, _| listed.contains(key.as_str()));
        let focused = entries.iter().position(|entry| match entry {
            Entry::Row(row, _) => focus.holds_keyboard(&row.key, window),
            _ => false,
        });
        drop(focus);
        self.left
            .borrow_mut()
            .update(keys.iter().copied().zip(entries.iter().cloned()), cx);
        let drawer = Entries {
            panel: cx.weak_entity(),
            store: self.store.clone(),
            session_id: self.session_id.clone(),
            hover: self.hover.clone(),
            focus: self.focus.clone(),
            compact,
        };
        let left = self.left.clone();
        let draw = clone_move!(drawer => move |index: usize, window: &mut Window, cx: &mut App| {
            drawer.render_entry(&entries[index], window, cx)
        });
        let leaving = move |key: u64, window: &mut Window, cx: &mut App| {
            let entry = left.borrow().get(key)?.clone();
            Some(drawer.render_entry(&entry, window, cx))
        };
        crate::scroll::VirtualList::measured("agents-list", keys.len(), draw)
            .keyed_live(keys, STEP, leaving)
            .measure_all()
            .page()
            .reveal(focused)
            .size_full()
            .min_w_0()
            .px(if compact {
                px(0.)
            } else {
                cx.theme().tokens.spacing.sm
            })
            .pb_3()
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;

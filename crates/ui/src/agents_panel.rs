//! The Agents view: a lead thread's dispatched agents and the provider-native
//! subagents of its transcript, in the desktop right panel and the phone sheet.
//! It shows what the host reports; delivery is never decided here.

use crate::widgets::TooltipTrigger as _;
use std::cell::RefCell;
use std::rc::Rc;

use agent::{ItemContent, ItemStatus, ProviderKind};
use gpui::{
    Action, AnyElement, App, Context, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_base::{h_flex, v_flex};
use serde::Deserialize;
use tcode_core::control::RemoteChildOp;
use tcode_core::notice::HostNotice;
use tcode_core::session::{EntryContent, LatestActivity};
use tcode_core::settlement::{AgentDelivery, AgentExecution, AgentReport};

use crate::chat::ChatView;
use crate::icon::{Icon, IconName};
use crate::material;
use crate::overlay::{DialogButtons, OverlayExt as _};
use crate::sizing::Sizable as _;
use crate::store::WorkspaceStore;
use crate::theme::ActiveTheme as _;
use crate::typography::TextRole as _;
use crate::widgets::button::{Button, ButtonVariant, ButtonVariants as _};
use crate::widgets::menu::DropdownMenu as _;
use crate::widgets::spinner::Spinner;
use crate::widgets::tooltip::Tooltip;
use gpui_base::PopoverState;

/// How long a value drawn here takes to glide to a new one.
const GLIDE: std::time::Duration = std::time::Duration::from_millis(200);

/// How long what is drawn here only some of the time takes to come in or go.
const SHOW: std::time::Duration = std::time::Duration::from_millis(200);

/// How long a row drawn here takes to fold in or out, or to move to a new place.
const ROWS: std::time::Duration = std::time::Duration::from_millis(200);

/// How long a part drawn here takes to cross-fade to another of its states.
const CHANGE: std::time::Duration = std::time::Duration::from_millis(200);

#[derive(Action, Clone, PartialEq, Eq, Deserialize)]
#[action(namespace = tcode_agents, no_json)]
struct AgentOpen(String);
#[derive(Action, Clone, PartialEq, Eq, Deserialize)]
#[action(namespace = tcode_agents, no_json)]
struct AgentStop(String);
#[derive(Action, Clone, PartialEq, Eq, Deserialize)]
#[action(namespace = tcode_agents, no_json)]
struct AgentSettle(String);
#[derive(Action, Clone, PartialEq, Eq, Deserialize)]
#[action(namespace = tcode_agents, no_json)]
struct AgentCancel(String);
#[derive(Action, Clone, PartialEq, Eq, Deserialize)]
#[action(namespace = tcode_agents, no_json)]
struct AgentStopBackground(String);
/// Stop, cancel or settle a subagent on another machine of the group, through
/// its lead's host.
#[derive(Action, Clone, PartialEq, Eq, Deserialize)]
#[action(namespace = tcode_agents, no_json)]
struct AgentRemoteOp {
    machine: String,
    thread_id: String,
    op: RemoteChildOp,
}

/// A subagent on another machine of the group, as its row's actions reach it.
#[derive(Clone)]
struct RemoteAgent {
    machine: String,
    thread_id: String,
    /// The op its lead still has to send it.
    pending: Option<RemoteChildOp>,
}

#[derive(Clone)]
struct AgentRow {
    key: String,
    title: String,
    provider: Option<ProviderKind>,
    /// The profile it runs on; absent on its provider's built-in one.
    profile_id: Option<String>,
    /// The model it runs on, and the reasoning effort it runs with, as
    /// reported.
    model: Option<String>,
    effort: Option<String>,
    /// Absent for a settled or archived agent the host reports no activity
    /// for.
    execution: Option<AgentExecution>,
    /// What it waits on the user for, when the host reports it waiting.
    attention: Option<Attention>,
    /// The branch it works on, when that is not its lead's.
    branch: Option<String>,
    /// Absent for a provider-native subagent.
    delivery: Option<AgentDelivery>,
    /// Whether the child's `report_result` reached its lead.
    report: AgentReport,
    archived: bool,
    /// What it is doing, while it runs and its host reports that.
    activity: Option<LatestActivity>,
    preview: Option<String>,
    /// The thread Open selects: the dispatched agent, or a native mirror.
    open: Option<String>,
    /// The dispatched agent that Stop, Settle and Cancel act on.
    agent: Option<String>,
    /// The piece of its lead's background work a native subagent runs as,
    /// while its harness lists it and stops it on its own, and no stop for
    /// it is out.
    stop_task: Option<String>,
    /// The provider that manages a native subagent.
    managed_by: Option<&'static str>,
    /// A native subagent's type, which its provider names it by.
    agent_type: Option<String>,
    /// When the latest run started and, once it has, ended (unix ms).
    started_at: Option<u64>,
    ended_at: Option<u64>,
    /// The name of the machine of the group it runs on, when it is not its
    /// lead's.
    machine: Option<String>,
    /// How it stands where its run says nothing: out of reach, or its
    /// machine gone from the group.
    standing: Option<AgentState>,
    /// What its lead still has to tell its machine, or why it may not be
    /// heard from, in place of what it is doing.
    note: Option<String>,
    /// The machine and thread a press opens, for an agent on another
    /// machine of the group while this window is linked to that machine.
    elsewhere: Option<(String, String)>,
    /// Why a press opens nothing, for an agent on a machine this window is
    /// not linked to.
    closed: Option<SharedString>,
    /// The agent on another machine of the group its actions reach, where
    /// this device may operate its lead's machine.
    remote: Option<RemoteAgent>,
}

impl AgentRow {
    /// "provider · model · effort"; a native row leaves the provider to the
    /// caption its list sits under.
    fn detail(&self) -> String {
        [
            self.machine.as_deref(),
            self.provider
                .filter(|_| self.managed_by.is_none())
                .map(|provider| provider.display_name()),
            self.model.as_deref(),
            self.effort.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }

    /// Its result, once what it is doing no longer takes that line.
    fn result(&self) -> Option<String> {
        self.preview.clone().filter(|_| self.activity.is_none())
    }

    /// What it waits on the user for, or else how its run stands.
    fn state(&self) -> Option<AgentState> {
        match self.attention {
            Some(attention) => Some(AgentState::Attention(attention)),
            None => self.standing.or(self.execution.map(AgentState::Execution)),
        }
    }

    /// How long its last run took, once it no longer runs.
    fn elapsed(&self) -> Option<String> {
        if self.execution.is_some_and(AgentExecution::running) {
            return None;
        }
        let started = self.started_at?;
        Some(crate::chat::format_elapsed_seconds(
            self.run_ended()?.saturating_sub(started),
        ))
    }

    /// Whether its elapsed time counts up with the clock: it runs, and its
    /// run started after the last one ended.
    fn clock_runs(&self) -> bool {
        self.execution.is_some_and(AgentExecution::running)
            && self.started_at.is_some()
            && self.run_ended().is_none()
    }

    /// When its last run ended. A start no later than the last end belongs to
    /// a finished run: a running agent whose next run has not started yet
    /// has no elapsed time.
    fn run_ended(&self) -> Option<u64> {
        let started = self.started_at?;
        self.ended_at.filter(|ended| *ended >= started)
    }
}

/// A lead thread's agents in the Agents view's groups, newest first.
#[derive(Default)]
pub(crate) struct Agents {
    needs_settle: Vec<AgentRow>,
    running: Vec<AgentRow>,
    native: Vec<AgentRow>,
    /// Dispatched agents whose result will not be delivered, not settled.
    done: Vec<AgentRow>,
    /// Agents whose thread is settled, dispatched or a native subagent's
    /// mirror: shown only on the Agents view's Settled shelf.
    settled: Vec<AgentRow>,
}

impl Agents {
    /// The thread's agents as the host reports them. Results are left out:
    /// only the lists that show them read them, see [`Self::with_results`].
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
        }
        let mut native = Vec::new();
        let mut settled_native = Vec::new();
        let mut seen_native = std::collections::HashSet::new();
        let provider = parent.map(|parent| parent.provider);
        let profile_id = parent.and_then(|parent| parent.profile_id.clone());
        let mut push_native = |sub: NativeRowInput<'_>| {
            if !seen_native.insert(sub.item_id.to_owned()) {
                return;
            }
            let mirror = live.iter().find(|meta| {
                meta.parent_session_id.as_deref() == Some(parent_id)
                    && meta.native_subagent.as_deref() == Some(sub.item_id)
            });
            let execution = match sub.status {
                ItemStatus::InProgress if sub.background => AgentExecution::Background,
                ItemStatus::InProgress => AgentExecution::Working,
                ItemStatus::Completed => AgentExecution::Finished,
                ItemStatus::Interrupted => AgentExecution::Interrupted,
                ItemStatus::Failed | ItemStatus::Declined => AgentExecution::Failed,
            };
            let group = if mirror.is_some_and(|meta| meta.is_settled()) {
                &mut settled_native
            } else {
                &mut native
            };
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
                attention: attention(mirror.map(|meta| meta.id.as_str())),
                // It runs in its lead's process, on its lead's checkout.
                branch: None,
                delivery: None,
                report: AgentReport::None,
                archived: false,
                activity: running_activity(mirror.map(|meta| meta.id.as_str()), execution),
                preview: sub.preview.map(compact).filter(|s| !s.is_empty()),
                open: mirror.map(|meta| meta.id.clone()),
                agent: None,
                stop_task: execution
                    .running()
                    .then(|| stop_task(sub.item_id))
                    .flatten(),
                managed_by: provider.map(|provider| provider.display_name()),
                agent_type: Some(sub.agent_type.to_owned()),
                // A native subagent's end is not reported, only its start.
                started_at: sub.started_at.filter(|_| execution.running()),
                ended_at: None,
                machine: None,
                standing: None,
                note: None,
                elsewhere: None,
                closed: None,
                remote: None,
            });
        };
        if let Some(status) = status {
            for sub in &status.native_subagents {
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
                    });
                }
            },
            cx,
        );
        native.reverse();
        native.sort_by_key(|row| !row.execution.is_some_and(AgentExecution::running));
        settled_native.reverse();

        let mut dispatched: Vec<_> = live
            .iter()
            .chain(store.archived_sessions())
            .filter(|meta| {
                meta.is_dispatched() && meta.parent_session_id.as_deref() == Some(parent_id)
            })
            .collect();
        dispatched.sort_by_key(|meta| std::cmp::Reverse(meta.created_at));
        let mut agents = Self {
            native,
            ..Self::default()
        };
        for meta in dispatched {
            let archived = meta.archived_at.is_some();
            // An archived agent has no reported activity; only its
            // settlement is known.
            let status = (!archived).then(|| store.agent_status(&meta.id)).flatten();
            let (execution, delivery) = match status {
                Some(status) => (Some(status.execution), status.delivery),
                // Nor does a settled one. An unsettled one is listed with
                // the running agents, its state unknown until the host
                // reports it.
                None => (None, AgentDelivery::of(meta, AgentExecution::Working)),
            };
            let row = AgentRow {
                key: meta.id.clone(),
                title: meta.title.clone(),
                provider: Some(meta.provider),
                profile_id: meta.profile_id.clone(),
                model: meta.model.clone(),
                effort: None,
                execution,
                attention: (!archived)
                    .then(|| attention(Some(meta.id.as_str())))
                    .flatten(),
                branch: meta
                    .worktree
                    .as_ref()
                    .map(|worktree| worktree.branch.clone())
                    .filter(|branch| lead_branch.as_ref() != Some(branch)),
                delivery: Some(delivery),
                report: status.map_or_else(|| meta.report(), |status| status.report),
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
                standing: None,
                note: None,
                elsewhere: None,
                closed: None,
                remote: None,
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

    /// Add each dispatched agent's result: the report its latest callback
    /// delivered to the lead, as the child wrote it.
    pub(crate) fn with_results(
        mut self,
        store: &WorkspaceStore,
        parent_id: &str,
        cx: &App,
    ) -> Self {
        let mut results = std::collections::HashMap::new();
        store.with_entries_for(
            Some(parent_id),
            |timeline| {
                for entry in &timeline.entries {
                    let Some(HostNotice::Orchestrate(callbacks)) =
                        crate::chat::model::user_notice(&entry.content)
                    else {
                        continue;
                    };
                    for callback in callbacks {
                        let report = compact(callback.report().unwrap_or_default());
                        if !report.is_empty() && callback.machine.is_none() {
                            results.insert(callback.child_id, report);
                        }
                    }
                }
            },
            cx,
        );
        for row in self
            .needs_settle
            .iter_mut()
            .chain(&mut self.done)
            .chain(&mut self.settled)
        {
            row.preview = results.remove(&row.key);
        }
        self
    }

    fn any_running(&self) -> bool {
        !self.running.is_empty()
            || self
                .native
                .iter()
                .any(|row| row.execution.is_some_and(AgentExecution::running))
    }

    /// Whether the lead has no agents at all, settled ones included.
    pub(crate) fn is_empty(&self) -> bool {
        self.count() == 0 && self.settled.is_empty()
    }

    /// How many agents are not settled: those the rail lists.
    pub(crate) fn count(&self) -> usize {
        self.needs_settle.len() + self.running.len() + self.native.len() + self.done.len()
    }

    /// The cue on the panel toggle and the phone pill: running work first,
    /// then results awaiting settle.
    pub(crate) fn cue(&self, cx: &App) -> Option<Hsla> {
        if self.any_running() {
            Some(cx.theme().primary)
        } else if !self.needs_settle.is_empty() {
            Some(cx.theme().warning)
        } else {
            None
        }
    }

    /// Every agent not settled as one line each, in the panel's order: those
    /// awaiting settle, the running ones, those not delivered, then the
    /// provider's own. A finished agent whose result awaits settle says that
    /// in place of how its run ended.
    pub(crate) fn lines(&self) -> Vec<AgentLine> {
        self.needs_settle
            .iter()
            .chain(&self.running)
            .chain(&self.done)
            .chain(&self.native)
            .map(|row| {
                let running = row.execution.is_some_and(AgentExecution::running);
                let state = match row.state() {
                    Some(AgentState::Execution(execution))
                        if !execution.running()
                            && row.delivery == Some(AgentDelivery::AwaitingSettle) =>
                    {
                        Some(AgentState::AwaitingSettle)
                    }
                    state => state,
                };
                AgentLine {
                    key: row.key.clone(),
                    title: row.title.clone(),
                    execution: row.execution,
                    state,
                    model: row.model.clone(),
                    effort: row.effort.clone(),
                    branch: row.branch.clone(),
                    activity: row.activity.clone(),
                    preview: row.result(),
                    running_since: row.started_at.filter(|started| {
                        running && !row.ended_at.is_some_and(|ended| ended >= *started)
                    }),
                    elapsed: row.elapsed(),
                    open: row.open.clone(),
                    elsewhere: row.elsewhere.clone(),
                }
            })
            .collect()
    }

    /// What the lead's agents wait on the user for, then the running work
    /// and the results awaiting settle.
    pub(crate) fn summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        let waiting = |attention| {
            self.needs_settle
                .iter()
                .chain(&self.running)
                .chain(&self.native)
                .chain(&self.done)
                .filter(|row| row.attention == Some(attention))
                .count()
        };
        match waiting(Attention::Approval) {
            0 => {}
            1 => parts.push(crate::tr!("agents.summary_approval_one").into_owned()),
            count => parts.push(crate::tr!("agents.summary_approval", count = count).into_owned()),
        }
        match waiting(Attention::Answer) {
            0 => {}
            1 => parts.push(crate::tr!("agents.summary_answer_one").into_owned()),
            count => parts.push(crate::tr!("agents.summary_answer", count = count).into_owned()),
        }
        let running = self.running.len()
            + self
                .native
                .iter()
                .filter(|row| row.execution.is_some_and(AgentExecution::running))
                .count();
        match running {
            0 => {}
            1 => parts.push(crate::tr!("agents.summary_running_one").into_owned()),
            count => parts.push(crate::tr!("agents.summary_running", count = count).into_owned()),
        }
        match self.needs_settle.len() {
            0 => {}
            1 => parts.push(crate::tr!("agents.summary_unsettled_one").into_owned()),
            count => parts.push(crate::tr!("agents.summary_unsettled", count = count).into_owned()),
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// What the agent whose thread is `open` goes by: its row's title, or
    /// its thread's.
    pub(crate) fn title(&self, store: &WorkspaceStore, open: &str) -> String {
        self.heading(open)
            .map(|heading| heading.title)
            .or_else(|| store.thread_meta(open).map(|meta| meta.title.clone()))
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| crate::tr!("agents.untitled").into_owned())
    }

    /// The row of the agent whose thread is `open`, as its lead's Agents
    /// view shows it.
    pub(crate) fn heading(&self, open: &str) -> Option<AgentHeading> {
        self.needs_settle
            .iter()
            .chain(&self.running)
            .chain(&self.native)
            .chain(&self.done)
            .chain(&self.settled)
            .find(|row| row.open.as_deref() == Some(open))
            .map(|row| AgentHeading {
                key: row.key.clone(),
                title: row.title.clone(),
                execution: row.execution,
            })
    }
}

/// The row of `child`, a subagent its lead started on another machine of the
/// group, and where it is listed: that machine's thread, read from that
/// machine's store while this window is linked to it, and otherwise from
/// what the lead's host keeps of it. Its actions go through the lead's host,
/// where this device may `operate` it.
fn remote_row(
    child: &tcode_core::control::RemoteChild,
    operate: bool,
    cx: &App,
) -> (AgentDelivery, AgentRow) {
    use tcode_core::control::RemoteChildState;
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
        RemoteChildState::Running => AgentDelivery::Running,
        // Its lead settled it, and its machine is yet to hear so.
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
    let notes = crate::machines::notes(child, standing, &machine, cx);
    let open = machine.store.is_some();
    let row = AgentRow {
        key: format!("{}@{}", child.thread_id, child.machine),
        title: meta
            .map(|meta| meta.title.clone())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| child.title.clone()),
        provider: meta.map(|meta| meta.provider),
        // Its profiles are its machine's, which the lead's store does not
        // hold.
        profile_id: None,
        model: meta.and_then(|meta| meta.model.clone()),
        effort: None,
        execution,
        attention,
        branch: meta
            .and_then(|meta| meta.worktree.as_ref())
            .map(|worktree| worktree.branch.clone()),
        delivery: Some(delivery),
        report: if child.report_taken.is_some() {
            AgentReport::Reported
        } else if child.state == RemoteChildState::Failed {
            AgentReport::Failed
        } else {
            AgentReport::None
        },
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
        standing: match standing {
            crate::machines::Standing::Unreachable => Some(AgentState::Unreachable),
            crate::machines::Standing::MachineLeft => Some(AgentState::MachineLeft),
            crate::machines::Standing::Execution(_) => None,
        },
        note: (!notes.is_empty()).then(|| notes.join(" · ")),
        elsewhere: open.then(|| (child.machine.clone(), child.thread_id.clone())),
        closed: (!open).then(|| crate::machines::not_open(&machine.name)),
        remote: operate.then(|| RemoteAgent {
            machine: child.machine.clone(),
            thread_id: child.thread_id.clone(),
            pending: child.pending,
        }),
    };
    (delivery, row)
}

/// What an agent's row says of it, for a surface that heads its thread.
pub(crate) struct AgentHeading {
    /// The row's key, which its status mark's motion is kept under.
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) execution: Option<AgentExecution>,
}

/// The line that says what an agent is doing, folding in under its row (each
/// `surface` keeps its own) and cross-fading to what it does next.
pub(crate) fn activity_line(
    surface: &str,
    key: &str,
    activity: Option<LatestActivity>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let id = format!("{surface}-activity-{key}");
    crate::motion::shown(SharedString::from(id.clone()), activity, SHOW, window, cx).map(|shown| {
        let text = crate::motion::cross_fade_part(
            SharedString::from(format!("{surface}-activity-text-{key}")),
            shown.value.clone(),
            CHANGE,
            window,
            cx,
            |activity: &LatestActivity, _, _| {
                div()
                    .w_full()
                    .overflow_hidden()
                    .child(crate::widgets::fade_text(activity_label(activity)))
                    .into_any_element()
            },
        );
        shown.fold(
            div()
                .debug_selector(move || id)
                .w_full()
                .pt_0p5()
                .text_secondary(false, cx)
                .text_color(cx.theme().muted_foreground)
                .child(text)
                .into_any_element(),
        )
    })
}

fn activity_label(activity: &LatestActivity) -> String {
    let label = match activity {
        LatestActivity::Thinking => crate::tr!("agents.activity_thinking"),
        LatestActivity::Writing => crate::tr!("agents.activity_writing"),
        LatestActivity::Command { text } => {
            crate::tr!("agents.activity_command", command = text.as_str())
        }
        LatestActivity::Edit { path } => crate::tr!(
            "agents.activity_edit",
            path = path.as_deref().unwrap_or_default()
        ),
        LatestActivity::Read { path } => crate::tr!("agents.activity_read", path = path.as_str()),
        LatestActivity::WebSearch { query } => {
            crate::tr!("agents.activity_search", query = query.as_str())
        }
        LatestActivity::Tool { name, target } => {
            let tool = crate::chat::tools::subject(agent::ToolName::parse(name));
            match target {
                Some(target) => crate::tr!(
                    "agents.activity_tool_target",
                    tool = tool.as_str(),
                    target = target.as_str()
                ),
                None => crate::tr!("agents.activity_tool", tool = tool.as_str()),
            }
        }
        LatestActivity::Subagent { description } => crate::tr!(
            "agents.activity_subagent",
            description = description.as_str()
        ),
        LatestActivity::Other { kind, summary } => {
            return match summary {
                Some(summary) => format!("{kind} · {summary}"),
                None => kind.clone(),
            };
        }
    };
    label.trim_end().to_owned()
}

/// What an agent waits on the user for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Attention {
    Approval,
    Answer,
}

/// The word an agent's row says of where it stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentState {
    Attention(Attention),
    /// Finished, and its result not yet settled into its lead.
    AwaitingSettle,
    Execution(AgentExecution),
    /// Running as last heard, on a machine out of this window's reach.
    Unreachable,
    /// Its machine left the group.
    MachineLeft,
}

impl AgentState {
    pub(crate) fn label(self) -> SharedString {
        match self {
            Self::Attention(Attention::Approval) => {
                crate::tr!("mobile.approval").into_owned().into()
            }
            Self::Attention(Attention::Answer) => crate::tr!("mobile.answer").into_owned().into(),
            Self::AwaitingSettle => crate::tr!("agents.delivery_awaiting").into_owned().into(),
            Self::Execution(execution) => execution_label(execution),
            Self::Unreachable => crate::tr!("machines.dispatch.unreachable")
                .into_owned()
                .into(),
            Self::MachineLeft => crate::tr!("machines.dispatch.machine_left")
                .into_owned()
                .into(),
        }
    }

    pub(crate) fn color(self, cx: &App) -> Hsla {
        match self {
            Self::Attention(Attention::Approval) | Self::AwaitingSettle => cx.theme().warning,
            Self::Attention(Attention::Answer) => cx.theme().primary,
            Self::Execution(execution) => execution_color(execution, cx),
            // Out of reach is not failed: the agent may still be running.
            Self::Unreachable | Self::MachineLeft => cx.theme().muted_foreground,
        }
    }
}

/// One of a lead's agents, as a list beside its thread names it.
#[derive(Clone, PartialEq)]
pub(crate) struct AgentLine {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) execution: Option<AgentExecution>,
    /// Where it stands, in a word.
    pub(crate) state: Option<AgentState>,
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    /// The branch it works on, when that is not its lead's.
    pub(crate) branch: Option<String>,
    /// What it is doing, while it runs.
    pub(crate) activity: Option<LatestActivity>,
    /// Its result, once it has one, on one line.
    pub(crate) preview: Option<String>,
    /// When the run under way started, while it runs.
    pub(crate) running_since: Option<u64>,
    /// How long its last run took, once it has finished.
    pub(crate) elapsed: Option<String>,
    /// The thread that shows it.
    pub(crate) open: Option<String>,
    /// The machine and thread a press opens, for an agent on another machine
    /// of the group while this window is linked to that machine.
    pub(crate) elsewhere: Option<(String, String)>,
}

/// The key the panel's row opening `id` has among the lead's origins.
fn panel_origin(id: String) -> SharedString {
    format!("agents-panel-{id}").into()
}

fn compact(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Open a thread reached from its lead: on the desktop, beside the thread
/// `host` shows, in `host` itself, that thread's right panel shut; as a page
/// over the lead in the compact layout, which has no host, no room beside
/// it, and goes back with its navigation. A thread a pane already shows
/// takes the keyboard there instead. An archived agent is reached the way
/// Settings → Archived Threads reaches every archived thread: unarchived.
/// Beside the lead, it comes out of `origin`, what was pressed to open it,
/// as the host records it ([`ChatView::side_origins`]).
///
/// `host` is the chat that drew what was pressed, not one found by the
/// lead's id: a thread can show in one pane and beside its own lead in
/// another, and the agent belongs in the pane the press came from.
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
            // A right panel covering the host's pane lies over the chat,
            // where the agent would show beneath it. One docked beside the
            // chat stays: the agent is in the chat's body.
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

/// Go back from `agent`, opened in its lead's place, to the lead, in the
/// pane it was drawn in, wherever the keyboard is.
pub(crate) fn back_to_lead(
    store: &Entity<WorkspaceStore>,
    lead: String,
    agent: Option<String>,
    cx: &mut App,
) {
    store.update(cx, |store, cx| store.show_thread_replacing(lead, agent, cx));
}

/// Ask before cancelling an agent, then `cancel` it.
fn confirm_cancel(window: &mut Window, cx: &mut App, cancel: impl Fn(&mut App) + 'static) {
    let cancel = std::rc::Rc::new(cancel);
    window.open_alert_dialog(cx, move |alert, _, _| {
        let cancel = cancel.clone();
        alert
            .title(crate::tr!("agents.cancel_title"))
            .description(crate::tr!("agents.cancel_description"))
            .button_props(
                DialogButtons::default()
                    .ok_text(crate::tr!("agents.cancel"))
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text(crate::tr!("agents.cancel_keep"))
                    .show_cancel(true),
            )
            .on_ok(move |_, _, cx| {
                cancel(cx);
                true
            })
    });
}

#[derive(Clone, Copy)]
enum BadgeStyle {
    Plain,
    Outline,
    Warning,
    Danger,
}

pub(crate) fn execution_color(execution: AgentExecution, cx: &App) -> Hsla {
    match execution {
        // Running in the background is running: it reads as Working does.
        AgentExecution::Working | AgentExecution::Background => cx.theme().primary,
        AgentExecution::Waiting => cx.theme().warning,
        AgentExecution::Finished => cx.theme().success,
        AgentExecution::Failed => cx.theme().danger,
        AgentExecution::Cancelled | AgentExecution::Interrupted => cx.theme().muted_foreground,
    }
}

pub(crate) fn execution_label(execution: AgentExecution) -> SharedString {
    crate::tr!(match execution {
        AgentExecution::Working => "agents.state_working",
        AgentExecution::Waiting => "agents.state_waiting",
        AgentExecution::Background => "agents.state_background",
        AgentExecution::Finished => "agents.state_finished",
        AgentExecution::Failed => "agents.state_failed",
        AgentExecution::Cancelled => "agents.state_cancelled",
        AgentExecution::Interrupted => "agents.state_interrupted",
    })
    .into_owned()
    .into()
}

/// The spinner while the agent `key` works, a dot in its state's colour
/// otherwise: one cross-fades into the other and the dot's colour glides.
pub(crate) fn status_mark(
    key: &str,
    execution: Option<AgentExecution>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let working = matches!(
        execution,
        Some(AgentExecution::Working | AgentExecution::Background)
    );
    let color = gpui_base::motion::transition(
        SharedString::from(format!("agent-status-color-{key}")),
        execution
            .filter(|_| !working)
            .map_or(cx.theme().muted_foreground, |execution| {
                execution_color(execution, cx)
            }),
        gpui_base::motion::Transition::new(GLIDE),
        window,
        cx,
    );
    crate::motion::cross_fade_part(
        SharedString::from(format!("agent-status-{key}")),
        working,
        CHANGE,
        window,
        cx,
        move |working, _, cx| {
            if *working {
                Spinner::new().color(cx.theme().primary).into_any_element()
            } else {
                crate::material::status_dot(color).into_any_element()
            }
        },
    )
}

pub struct AgentsPanel {
    store: Entity<WorkspaceStore>,
    session_id: Option<String>,
    /// Whether the panel is on screen and so holds the store's archived
    /// threads, from which archived agents come.
    shown: bool,
    /// Whether the Settled shelf is open.
    settled_expanded: bool,
    /// The row the pointer is over, whose actions fade in over its time.
    hover: crate::motion::ListHover,
    /// The phone sheet this panel fills, dismissed when an agent opens.
    sheet: Option<WeakEntity<PopoverState>>,
    /// What the entries that left the list showed, as they fold away.
    left: Rc<RefCell<crate::scroll::LeftRows<Entry>>>,
    focus: Rc<RefCell<ActionFocus>>,
    /// The stores of the machines the lead started agents on.
    machines: crate::machines::Followed,
    _subscriptions: Vec<Subscription>,
}

impl AgentsPanel {
    /// The agents of `session_id`'s thread, shown through [`Self::set_shown`]
    /// by the host: the right panel's Agents tab, or the phone's sheet.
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
            hover: crate::motion::ListHover::new(crate::material::HOVER),
            sheet: None,
            left: Rc::new(RefCell::new(crate::scroll::LeftRows::over(ROWS))),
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

    /// The actions a row offers, with their icons and the action each sends.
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
            // What is still to be sent is not offered again, nor anything
            // else once a cancel is.
            let offered = |wanted: RemoteChildOp| match remote.pending {
                Some(RemoteChildOp::Cancel) => false,
                Some(pending) => pending != wanted,
                None => true,
            };
            match row.delivery {
                Some(AgentDelivery::Running) => {
                    if offered(RemoteChildOp::Interrupt) {
                        actions.push((
                            IconName::Square,
                            crate::tr!("agents.stop").into_owned().into(),
                            op(RemoteChildOp::Interrupt),
                        ));
                    }
                }
                Some(AgentDelivery::AwaitingSettle) => {
                    if offered(RemoteChildOp::Settle) {
                        actions.push((
                            IconName::CircleCheck,
                            crate::tr!("agents.settle").into_owned().into(),
                            op(RemoteChildOp::Settle),
                        ));
                    }
                }
                _ => return actions,
            }
            if offered(RemoteChildOp::Cancel) {
                actions.push((
                    IconName::CircleX,
                    crate::tr!("agents.cancel").into_owned().into(),
                    op(RemoteChildOp::Cancel),
                ));
            }
            return actions;
        }
        if let Some(task) = row.stop_task.clone() {
            actions.push((
                IconName::Square,
                crate::tr!("background.stop_task").into_owned().into(),
                Box::new(AgentStopBackground(task)),
            ));
        }
        let Some(agent) = row.agent.clone().filter(|_| !row.archived) else {
            return actions;
        };
        match row.delivery {
            Some(AgentDelivery::Running) => {
                actions.push((
                    IconName::Square,
                    crate::tr!("agents.stop").into_owned().into(),
                    Box::new(AgentStop(agent.clone())),
                ));
                actions.push((
                    IconName::CircleX,
                    crate::tr!("agents.cancel").into_owned().into(),
                    Box::new(AgentCancel(agent)),
                ));
            }
            Some(AgentDelivery::AwaitingSettle) => {
                actions.push((
                    IconName::CircleCheck,
                    crate::tr!("agents.settle").into_owned().into(),
                    Box::new(AgentSettle(agent.clone())),
                ));
                actions.push((
                    IconName::CircleX,
                    crate::tr!("agents.cancel").into_owned().into(),
                    Box::new(AgentCancel(agent)),
                ));
            }
            _ => {}
        }
        actions
    }

    fn badge(label: SharedString, style: BadgeStyle, cx: &App) -> gpui::Div {
        let theme = cx.theme();
        let none = gpui::transparent_black();
        let (bg, fg) = match style {
            BadgeStyle::Plain | BadgeStyle::Outline => (none, theme.muted_foreground),
            BadgeStyle::Warning => (theme.warning.opacity(0.12), theme.warning),
            BadgeStyle::Danger => (theme.danger.opacity(0.12), theme.danger),
        };
        material::semantic_chip(label, bg, fg, cx)
            .flex()
            .gap_1()
            .items_center()
            .when(matches!(style, BadgeStyle::Outline), |badge| {
                badge.border_1().border_color(theme.border)
            })
    }

    /// A row's badges, keyed by what each says: (key, style, checked).
    fn delivery_badges(row: &AgentRow) -> Vec<(SharedString, (BadgeStyle, bool))> {
        let mut badges = Vec::new();
        match row.delivery {
            Some(AgentDelivery::AwaitingSettle) => badges.push((
                "agents.delivery_awaiting".into(),
                (BadgeStyle::Warning, false),
            )),
            Some(AgentDelivery::NotDelivered) => badges.push((
                "agents.delivery_not_delivered".into(),
                (BadgeStyle::Plain, false),
            )),
            // A settled row is listed under Settled, which says it.
            Some(AgentDelivery::Running | AgentDelivery::Settled) | None => {}
        }
        match row.report {
            AgentReport::Reported => {
                badges.push(("agents.report_reported".into(), (BadgeStyle::Plain, true)))
            }
            AgentReport::Unreported => badges.push((
                "agents.report_unreported".into(),
                (BadgeStyle::Warning, false),
            )),
            AgentReport::Failed => {
                badges.push(("agents.report_failed".into(), (BadgeStyle::Danger, false)))
            }
            AgentReport::None | AgentReport::Expected => {}
        }
        if row.archived {
            badges.push(("agents.archived".into(), (BadgeStyle::Outline, false)));
        }
        badges
    }

    fn render_empty(cx: &App) -> AnyElement {
        material::empty_state(
            Icon::new(IconName::Users),
            crate::tr!("agents.empty_title"),
            String::new(),
            cx,
        )
        .into_any_element()
    }
}

/// What drawing the list's entries takes of the panel. The list draws them
/// as it lays out, after the panel has rendered: updating the panel then
/// would count as changing it, and build it again on the next frame.
#[derive(Clone)]
struct Entries {
    panel: WeakEntity<AgentsPanel>,
    store: Entity<WorkspaceStore>,
    session_id: Option<String>,
    hover: crate::motion::ListHover,
    focus: Rc<RefCell<ActionFocus>>,
    compact: bool,
}

/// The focus handles of each row's actions, by row, kept while the row is
/// listed whether the list draws it or not.
#[derive(Default)]
struct ActionFocus(std::collections::HashMap<String, Vec<gpui::FocusHandle>>);

impl ActionFocus {
    /// The handles of row `key`'s `count` actions.
    fn handles(&mut self, key: &str, count: usize, cx: &mut App) -> Vec<gpui::FocusHandle> {
        let handles = self.0.entry(key.to_owned()).or_default();
        while handles.len() < count {
            handles.push(cx.focus_handle());
        }
        handles[..count].to_vec()
    }

    /// Whether one of row `key`'s actions holds the keyboard's focus.
    fn holds_keyboard(&self, key: &str, window: &Window) -> bool {
        window.last_input_was_keyboard()
            && self
                .0
                .get(key)
                .is_some_and(|handles| handles.iter().any(|handle| handle.is_focused(window)))
    }
}

impl Entries {
    /// One entry of the list, carrying the gap under it, so the gap goes
    /// with it.
    fn render_entry(&self, entry: &Entry, window: &mut Window, cx: &mut App) -> AnyElement {
        let compact = self.compact;
        let inset = px(if compact {
            material::COMPACT_PAGE_INSET
        } else {
            material::CARD_INSET
        });
        let entry = match entry {
            Entry::SettleAll { disabled } => {
                let parent_id = self.session_id.clone();
                div()
                    .px(inset)
                    .py_2()
                    .debug_selector(|| "agents-settle-all".into())
                    .child(
                        Button::new("agents-settle-all")
                            .w_full()
                            .outline()
                            .small()
                            .label(crate::tr!("agents.settle_all"))
                            .touch(compact)
                            .disabled(*disabled)
                            .on_click({
                                let store = self.store.clone();
                                move |_, _, cx| {
                                    if let Some(id) = parent_id.clone() {
                                        store.update(cx, |store, _| store.settle_children(id));
                                    }
                                }
                            }),
                    )
                    .into_any_element()
            }
            Entry::Summary(summary) => div()
                .px(inset)
                .py_2()
                .text_secondary(compact, cx)
                .debug_selector(|| "agents-summary".into())
                .child(summary.clone())
                .into_any_element(),
            Entry::Row(row) => self.render_row(row, compact, window, cx),
            Entry::NativeCaption(provider) => material::list_caption(
                crate::tr!(
                    "agents.provider_subagents",
                    provider = provider.map_or_else(
                        || crate::tr!("providers.harness.unnamed").into_owned(),
                        str::to_owned
                    )
                )
                .into_owned()
                .into(),
                compact,
                cx,
            )
            .into_any_element(),
            Entry::ReadOnly => div()
                .px(inset)
                .py_1()
                .text_secondary(compact, cx)
                .child(crate::tr!("agents.readonly"))
                .into_any_element(),
            Entry::SettledHeader { count, expanded } => {
                let label: SharedString = crate::tr!("agents.settled_count", count = *count)
                    .into_owned()
                    .into();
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
                    .on_click({
                        let panel = self.panel.clone();
                        move |_, _, cx| {
                            panel
                                .update(cx, |this, cx| {
                                    this.settled_expanded = !this.settled_expanded;
                                    cx.notify();
                                })
                                .ok();
                        }
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .gap_1p5()
                            .items_center()
                            .text_caption(cx)
                            .child(crate::widgets::Chevron::new(
                                "agents-settled-chevron",
                                *expanded,
                            ))
                            .child(crate::widgets::fade_text(label)),
                    )
                    .into_any_element()
            }
        };
        div().w_full().pb_0p5().child(entry).into_any_element()
    }

    fn render_row(
        &self,
        row: &AgentRow,
        compact: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let group = SharedString::from(format!("agent-row-{}", row.key));
        let title = if row.title.trim().is_empty() {
            crate::tr!("agents.untitled").into_owned()
        } else {
            row.title.clone()
        };
        // A machine that lets this device only view it takes none of them.
        let actions = if self.store.read(cx).view_only() {
            Vec::new()
        } else {
            AgentsPanel::row_actions(row)
        };
        // Hover reveals the actions over the elapsed time; a touch screen has
        // no hover, so there they stand in its place.
        let coarse = crate::window_seam::is_mobile(cx);
        let inline_actions = !compact && !actions.is_empty();
        // A running clock ticks in a view of its own, only while it is drawn.
        let elapsed = match row.started_at.filter(|_| row.clock_runs()) {
            Some(started) => Some(
                crate::widgets::clock::Clock::since(
                    SharedString::from(format!("agent-elapsed-{}", row.key)),
                    self.store.read(cx).host_moment_here(started),
                    |elapsed| crate::chat::format_elapsed_seconds(elapsed).into(),
                )
                .into_any_element(),
            ),
            None => row.elapsed().map(IntoElement::into_any_element),
        }
        .filter(|_| !(inline_actions && coarse));
        // The actions fade in over the time as the pointer comes onto the
        // row, and the time fades out under them.
        // Each action button tracks a handle the panel keeps, so the actions
        // also fade in while the keyboard holds focus on one of them, and
        // the focus outlives the row scrolled out of the list.
        let focus = self.focus.borrow_mut().handles(&row.key, actions.len(), cx);
        let keyboard = self.focus.borrow().holds_keyboard(&row.key, window);
        let reveal = if inline_actions && !coarse {
            let focused = gpui_base::motion::transition(
                (group.clone(), "action-focus-reveal"),
                if keyboard { 1f32 } else { 0. },
                gpui_base::motion::Transition::new(GLIDE),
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
                .when(inline_actions, |slot| {
                    slot.child(
                        h_flex()
                            .absolute()
                            .right_0()
                            .top_0()
                            .gap_0p5()
                            // Opacity, not visibility, keeps the buttons tab
                            // stops so keyboard focus can reveal them.
                            .when(!coarse, |cluster| cluster.opacity(reveal))
                            .children(actions.iter().enumerate().map(
                                |(index, (icon, label, action))| {
                                    let action = action.boxed_clone();
                                    Button::new(SharedString::from(format!(
                                        "agent-action-{}-{index}",
                                        row.key
                                    )))
                                    .ghost()
                                    .xsmall()
                                    .icon(Icon::new(icon.clone()).text_color(muted))
                                    .aria_label(label.clone())
                                    .tooltip(label.clone())
                                    .track_focus(&focus[index])
                                    .on_click(
                                        move |_, window, cx| {
                                            cx.stop_propagation();
                                            window.dispatch_action(action.boxed_clone(), cx);
                                        },
                                    )
                                },
                            )),
                    )
                })
        });
        // A badge that comes or goes widens in or narrows away, carrying
        // the gap before it.
        let badges = crate::motion::keyed_across(
            SharedString::from(format!("agent-badges-{}", row.key)),
            AgentsPanel::delivery_badges(row),
            ROWS,
            window,
            cx,
            |key, (style, checked), _, cx| {
                div()
                    .pl_2()
                    .child(
                        AgentsPanel::badge(
                            SharedString::from(crate::tr!(key.as_ref()).into_owned()),
                            *style,
                            cx,
                        )
                        .when(*checked, |badge| badge.child(Icon::new(IconName::Check))),
                    )
                    .into_any_element()
            },
        )
        .render(h_flex().flex_none().items_center());
        let line_one = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .text_body(compact, cx)
            .child(status_mark(&row.key, row.execution, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl_2()
                    .overflow_hidden()
                    .child(crate::widgets::fade_text(title.clone())),
            )
            .child(badges)
            .children(trailing.map(|trailing| div().pl_2().child(trailing)));
        let line_two = h_flex()
            .w_full()
            .min_w_0()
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
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .child(crate::widgets::fade_text(row.detail())),
            )
            .when_some(row.state(), |line, state| {
                line.child(div().flex_none().child("·")).child(
                    div()
                        .flex_none()
                        .text_color(state.color(cx))
                        .child(crate::widgets::fade_text(state.label())),
                )
            });
        let activity = activity_line("agent", &row.key, row.activity.clone(), window, cx);
        let note = row.note.clone().map(|note| {
            let key = row.key.clone();
            div()
                .debug_selector(move || format!("agent-note-{key}"))
                .w_full()
                .pt_0p5()
                .text_secondary(false, cx)
                .text_color(muted)
                .child(crate::widgets::fade_text(note))
        });
        // The result's preview folds in under the row as it arrives.
        let failed = row.execution == Some(AgentExecution::Failed);
        let preview = crate::motion::shown(
            SharedString::from(format!("agent-preview-{}", row.key)),
            row.result(),
            SHOW,
            window,
            cx,
        )
        .map(|shown| {
            shown.fold(
                div().w_full().pt_0p5().child(
                    div()
                        .w_full()
                        .text_secondary(false, cx)
                        .line_clamp(2)
                        .overflow_hidden()
                        .text_color(if failed { cx.theme().danger } else { muted })
                        .child(crate::widgets::fade_text(shown.value.clone())),
                ),
            )
        });
        let content = v_flex()
            .flex_1()
            .min_w_0()
            .child(line_one)
            .child(line_two.pt_0p5())
            .children(activity)
            .children(note)
            .children(preview);
        let label = SharedString::from(title);
        let open = row.open.clone();
        // The list says once, under the native rows, that they are read-only.
        let readonly = row.managed_by.and(row.agent_type.clone());
        let base = material::panel_row(
            SharedString::from(format!("agent-{}", row.key)),
            label,
            compact,
            cx,
        )
        .child(self.hover.hitbox(row.key.clone()))
        .child(content)
        .when(compact && !actions.is_empty(), |row_el| {
            let actions: Vec<_> = row
                .open
                .iter()
                .map(|id| {
                    (
                        SharedString::from(crate::tr!("agents.open").into_owned()),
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
                    SharedString::from(format!("agent-more-{}", row.key)),
                    IconName::Ellipsis,
                    crate::tr!("mobile.more_actions"),
                    true,
                )
                .dropdown_menu(move |menu, _, _| {
                    actions.iter().fold(menu, |menu, (label, action)| {
                        menu.menu(label.clone(), action.boxed_clone())
                    })
                }),
            )
        });
        // What the agent beside the lead grows out of: the lead's chat
        // records where the row is.
        let origins = self
            .session_id
            .as_deref()
            .and_then(|lead| crate::shell::side_host_for(&self.store.read(cx).thread_key(lead), cx))
            .map(|chat| chat.read(cx).side_origins().clone());
        let origin = open.clone().map(panel_origin);
        let row_el = base
            .group(group)
            .debug_selector({
                let key = row.key.clone();
                move || format!("agent-row-{key}")
            })
            .when_some(open, |row_el, id| {
                row_el.cursor_pointer().on_click(move |_, window, cx| {
                    window.dispatch_action(Box::new(AgentOpen(id.clone())), cx);
                })
            })
            .when_some(row.elsewhere.clone(), |row_el, (machine, thread)| {
                row_el.cursor_pointer().on_click(move |_, _, cx| {
                    crate::machines::open_thread(&machine, &thread, None, cx);
                })
            })
            .when_some(row.closed.clone(), |row_el, closed| {
                row_el.with_tooltip(move |_, _| Tooltip::new(closed.to_string()))
            })
            .when_some(readonly, |row_el, text| {
                row_el.with_tooltip(move |_, _| Tooltip::new(text.clone()))
            })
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
        let root = v_flex()
            .id("agents-panel")
            .size_full()
            .min_w_0()
            .on_action(cx.listener(Self::on_open))
            .on_action(cx.listener(Self::on_stop))
            .on_action(cx.listener(Self::on_stop_background))
            .on_action(cx.listener(Self::on_settle))
            .on_action(cx.listener(Self::on_cancel))
            .on_action(cx.listener(Self::on_remote_op));
        // The empty state and the list cross-fade as the first agent starts
        // or the last one goes. The current one stays in flow: the phone
        // sheet is as tall as what it holds, and gives layers that only
        // fill it no height.
        let fade = crate::motion::CrossFade::new(
            "agents-empty-or-list",
            usize::from(!agents.is_empty()),
            2,
            CHANGE,
            window,
            cx,
        )
        .column()
        .span();
        let mut layers = Vec::new();
        if fade.shows(0) {
            layers.push((0, Self::render_empty(cx)));
        }
        if fade.shows(1) {
            layers.push((1, self.render_list(&agents, compact, window, cx)));
        }
        root.child(fade.render(layers).flex_1().min_h_0().w_full())
    }
}

/// One entry of the agents list.
#[derive(Clone)]
enum Entry {
    SettleAll {
        disabled: bool,
    },
    Summary(String),
    Row(Box<AgentRow>),
    /// Names the provider that runs the native subagents listed under it.
    NativeCaption(Option<&'static str>),
    ReadOnly,
    SettledHeader {
        count: usize,
        expanded: bool,
    },
}

impl AgentsPanel {
    /// The list keyed by entry, so a row that moves from one group to
    /// another glides there, rows that come or go fold in or away, and the
    /// settled rows fold open and shut under their shelf's header at the end. It lays out only the
    /// entries in view: a lead can run scores of agents.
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
        let row = |row: &AgentRow| {
            (
                SharedString::from(format!("row-{}", row.key)),
                Entry::Row(Box::new(row.clone())),
            )
        };
        entries.extend(
            agents
                .needs_settle
                .iter()
                .chain(&agents.running)
                .chain(&agents.done)
                .map(row),
        );
        if !agents.native.is_empty() {
            let provider = agents.native.first().and_then(|row| row.managed_by);
            entries.push(("native-caption".into(), Entry::NativeCaption(provider)));
            entries.extend(agents.native.iter().map(row));
            if provider.is_some() {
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
                entries.extend(agents.settled.iter().map(row));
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
                Entry::Row(row) => Some(row.key.as_str()),
                _ => None,
            })
            .collect();
        let mut focus = self.focus.borrow_mut();
        focus.0.retain(|key, _| listed.contains(key.as_str()));
        // The row the keyboard is on is scrolled into view, where it can
        // be seen and stays drawn.
        let focused = entries.iter().position(|entry| match entry {
            Entry::Row(row) => focus.holds_keyboard(&row.key, window),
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
        let draw = {
            let drawer = drawer.clone();
            move |index: usize, window: &mut Window, cx: &mut App| {
                drawer.render_entry(&entries[index], window, cx)
            }
        };
        let leaving = move |key: u64, window: &mut Window, cx: &mut App| {
            let entry = left.borrow().get(key)?.clone();
            Some(drawer.render_entry(&entry, window, cx))
        };
        crate::scroll::VirtualList::measured("agents-list", keys.len(), draw)
            .keyed_live(keys, ROWS, leaving)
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

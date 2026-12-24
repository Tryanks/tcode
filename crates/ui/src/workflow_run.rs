use crate::ui_prelude::*;
use std::collections::{HashMap, HashSet};

use agent::{ItemContent, ItemStatus, RunPlace, Workflow};
use tcode_core::project::SessionMeta;
use tcode_core::session::{EntryContent, LatestActivity, Timeline, TimelineEntry};
use tcode_protocol::{AskingKind, NativeSubagentStatus, SessionStatus, SubagentAsking};

use crate::chat::model::one_line;
use crate::store::{Attention, SubThreadState, WorkspaceStore};

pub(crate) struct Mirrors<'a> {
    store: &'a WorkspaceStore,
    threads: HashMap<&'a str, &'a SessionMeta>,
    asking: HashMap<&'a str, Attention>,
}

impl<'a> Mirrors<'a> {
    pub(crate) fn of(store: &'a WorkspaceStore, lead: &str) -> Self {
        let mut threads = HashMap::new();
        for meta in store.sidebar_sessions() {
            if meta.parent_session_id.as_deref() == Some(lead)
                && let Some(item) = meta.native_subagent.as_deref()
            {
                threads.entry(item).or_insert(meta);
            }
        }
        let mut asking = HashMap::new();
        for asker in store.asking(lead) {
            let item = asker.item_id.as_str();
            match asker.kind {
                AskingKind::Approval => {
                    asking.insert(item, Attention::Approval);
                }
                AskingKind::Question => {
                    asking.entry(item).or_insert(Attention::Answer);
                }
            }
        }
        Self {
            store,
            threads,
            asking,
        }
    }

    pub(crate) fn thread(&self, item: &str) -> Option<&'a SessionMeta> {
        self.threads.get(item).copied()
    }

    pub(crate) fn attention(&self, item: &str) -> Option<Attention> {
        self.asking.get(item).copied()
    }
}

pub(crate) fn workflow(entry: &TimelineEntry) -> Option<(&Workflow, ItemStatus)> {
    match &entry.content {
        EntryContent::Item(ItemContent::ToolCall {
            workflow: Some(workflow),
            status,
            ..
        }) => Some((workflow, *status)),
        _ => None,
    }
}

pub(crate) fn asker_named(asker: &SubagentAsking) -> (&str, &str) {
    if asker.run.is_some() {
        (&asker.description, "")
    } else {
        (&asker.agent_type, &asker.description)
    }
}

#[derive(Clone)]
pub(crate) struct RunAgent {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) agent_type: String,
    pub(crate) state: SubThreadState,
    pub(crate) reused: bool,
    pub(crate) activity: Option<LatestActivity>,
    pub(crate) said: Option<String>,
    pub(crate) open: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) started_at: Option<u64>,
    pub(crate) ended_at: Option<u64>,
}

struct Told<'a> {
    id: &'a str,
    label: &'a str,
    agent_type: &'a str,
    status: ItemStatus,
    place: &'a RunPlace,
    summary: Option<&'a str>,
    model: Option<&'a str>,
    effort: Option<&'a str>,
    started_at: Option<u64>,
    ended_at: Option<u64>,
}

impl RunAgent {
    fn of(told: Told<'_>, mirrors: &Mirrors<'_>) -> Self {
        let original = told.place.cached_from.as_deref();
        let thread = mirrors.thread(original.unwrap_or(told.id));
        let state = if told.place.queued && told.status == ItemStatus::InProgress {
            SubThreadState::Queued
        } else {
            SubThreadState::of_item(told.status, false, mirrors.attention(told.id))
        };
        Self {
            key: told.id.to_owned(),
            label: Some(one_line(told.label))
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| told.agent_type.to_owned()),
            agent_type: told.agent_type.to_owned(),
            state,
            reused: original.is_some(),
            activity: thread
                .filter(|_| state.running())
                .and_then(|meta| mirrors.store.latest_activity(&meta.id)),
            said: told
                .summary
                .and_then(|text| text.lines().map(str::trim).find(|line| !line.is_empty()))
                .map(str::to_owned),
            open: thread.map(|meta| meta.id.clone()),
            model: told.model.map(str::to_owned),
            effort: told.effort.map(str::to_owned),
            started_at: told.started_at.filter(|_| original.is_none()),
            ended_at: told.ended_at,
        }
    }

    pub(crate) fn asks(&self) -> bool {
        matches!(
            self.state,
            SubThreadState::NeedsApproval | SubThreadState::Asking
        )
    }

    pub(crate) fn ended(&self) -> bool {
        !self.state.running() && self.state != SubThreadState::Queued
    }

    pub(crate) fn since(&self) -> Option<u64> {
        self.started_at.filter(|_| self.state.running())
    }

    pub(crate) fn ran(&self) -> Option<u64> {
        let ended = self.ended_at.filter(|_| self.ended())?;
        Some(ended.saturating_sub(self.started_at?))
    }

    fn rank(&self) -> u8 {
        match self.state {
            SubThreadState::NeedsApproval | SubThreadState::Asking => 0,
            SubThreadState::Queued => 2,
            state if state.running() => 1,
            _ => 3,
        }
    }
}

pub(crate) struct RunPhase {
    pub(crate) key: String,
    pub(crate) title: Option<String>,
    pub(crate) agents: Vec<RunAgent>,
}

impl RunPhase {
    pub(crate) fn state(&self) -> Option<SubThreadState> {
        let first = self.agents.first()?;
        if !first.ended() {
            return Some(first.state);
        }
        let worst = [
            SubThreadState::Failed,
            SubThreadState::Interrupted,
            SubThreadState::Declined,
        ]
        .into_iter()
        .find(|state| self.agents.iter().any(|agent| agent.state == *state));
        Some(worst.unwrap_or(SubThreadState::Completed))
    }

    pub(crate) fn active(&self) -> bool {
        self.agents.iter().any(|agent| agent.state.running())
    }

    pub(crate) fn head(&self, run: &str) -> Option<PhaseHead> {
        let count = |wanted: fn(&RunAgent) -> bool| {
            self.agents.iter().filter(|agent| wanted(agent)).count()
        };
        Some(PhaseHead {
            key: format!("{run}/{}", self.key),
            title: self.title.clone()?,
            done: count(RunAgent::ended),
            total: self.agents.len(),
            failed: count(|agent| agent.state == SubThreadState::Failed),
        })
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct PhaseHead {
    pub(crate) key: String,
    pub(crate) title: String,
    done: usize,
    total: usize,
    failed: usize,
}

impl PhaseHead {
    pub(crate) fn counts(&self, cx: &App) -> gpui::Div {
        let failed = (self.failed > 0).then(|| {
            div()
                .flex_none()
                .text_color(cx.theme().danger_foreground)
                .child(tr_s!("workflow.failed", count = self.failed))
        });
        let counted = if self.total == 0 {
            tr_s!("workflow.not_started")
        } else {
            format!("{} / {}", self.done, self.total)
        };
        kids!(
            h_flex().flex_none().gap_2().whitespace_nowrap(),
            ..failed,
            div().flex_none().child(counted)
        )
    }
}

pub(crate) struct Run {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) name: Option<String>,
    pub(crate) state: SubThreadState,
    pub(crate) live: bool,
    pub(crate) started_at: Option<u64>,
    pub(crate) ended_at: Option<u64>,
    pub(crate) phases: Vec<RunPhase>,
}

struct Ran<'a> {
    id: &'a str,
    workflow: &'a Workflow,
    status: ItemStatus,
    started_at: Option<u64>,
    ended_at: Option<u64>,
}

impl Run {
    fn new<'a>(
        ran: Ran<'_>,
        background: bool,
        agents: impl Iterator<Item = Told<'a>>,
        mirrors: &Mirrors<'_>,
    ) -> Self {
        let listed = &ran.workflow.phases;
        let mut phases = vec![RunPhase {
            key: "agents".into(),
            title: None,
            agents: Vec::new(),
        }];
        phases.extend(listed.iter().map(|phase| RunPhase {
            key: phase.index.to_string(),
            title: Some(phase.title.clone()),
            agents: Vec::new(),
        }));
        for told in agents {
            let phase = told.place.phase;
            let at = listed
                .iter()
                .position(|listed| Some(listed.index) == phase)
                .map_or(0, |at| at + 1);
            phases[at].agents.push(RunAgent::of(told, mirrors));
        }
        phases.retain(|phase| phase.title.is_some() || !phase.agents.is_empty());
        for phase in &mut phases {
            phase.agents.sort_by_key(RunAgent::rank);
        }
        let live = ran.status == ItemStatus::InProgress;
        let asking = phases
            .iter()
            .filter(|_| live)
            .flat_map(|phase| &phase.agents)
            .find(|agent| agent.asks());
        let name = one_line(&ran.workflow.name);
        let title = one_line(&ran.workflow.description);
        let (title, name) = match (title.is_empty(), name.is_empty()) {
            (false, false) => (title, Some(name)),
            (false, true) => (title, None),
            (true, false) => (name, None),
            (true, true) => (crate::tr_s!("workflow.untitled"), None),
        };
        Self {
            key: ran.id.to_owned(),
            title,
            name,
            state: asking.map_or_else(
                || SubThreadState::of_item(ran.status, background, None),
                |agent| agent.state,
            ),
            live,
            started_at: ran.started_at,
            ended_at: ran.ended_at.filter(|_| !live),
            phases,
        }
    }

    pub(crate) fn of_entry(
        entry: &TimelineEntry,
        background: bool,
        mirrors: &Mirrors<'_>,
    ) -> Option<Self> {
        let (workflow, status) = workflow(entry)?;
        let agents = entry.agents.iter().filter_map(|agent| {
            let ItemContent::Subagent {
                agent_type,
                description,
                status,
                summary,
                model,
                effort,
                in_run: Some(place),
            } = &agent.content
            else {
                return None;
            };
            Some(Told {
                id: &agent.id,
                label: description,
                agent_type,
                status: *status,
                place,
                summary: summary.as_deref(),
                model: model.as_deref(),
                effort: effort.as_deref(),
                started_at: agent.ts,
                ended_at: agent.finished_ts,
            })
        });
        let ran = Ran {
            id: &entry.id,
            workflow,
            status,
            started_at: entry.ts,
            ended_at: entry.finished_ts,
        };
        Some(Self::new(ran, background, agents, mirrors))
    }

    pub(crate) fn listed(
        status: Option<&SessionStatus>,
        timeline: Option<&Timeline>,
        mirrors: &Mirrors<'_>,
    ) -> Vec<Self> {
        let held: Vec<&TimelineEntry> = timeline
            .into_iter()
            .flat_map(|timeline| &timeline.entries)
            .map(|entry| entry.as_ref())
            .filter(|entry| workflow(entry).is_some())
            .collect();
        let summaries: HashMap<&str, &str> = held
            .iter()
            .flat_map(|entry| &entry.agents)
            .filter_map(|agent| match &agent.content {
                ItemContent::Subagent { summary, .. } => {
                    Some((agent.id.as_str(), summary.as_deref()?))
                }
                _ => None,
            })
            .collect();
        let mut members: HashMap<&str, Vec<(&NativeSubagentStatus, &RunPlace)>> = HashMap::new();
        for agent in status.iter().flat_map(|status| &status.native_subagents) {
            if let (Some(run), Some(place)) = (agent.run.as_deref(), agent.place.as_ref()) {
                members.entry(run).or_default().push((agent, place));
            }
        }
        let told = status.map_or(&[][..], |status| status.workflow_runs.as_slice());
        let mut runs: Vec<Self> = told
            .iter()
            .map(|run| {
                let agents = members.remove(run.item_id.as_str()).unwrap_or_default();
                let agents = agents.into_iter().map(|(agent, place)| Told {
                    id: &agent.item_id,
                    label: &agent.description,
                    agent_type: &agent.agent_type,
                    status: agent.status,
                    place,
                    summary: summaries.get(agent.item_id.as_str()).copied(),
                    model: agent.model.as_deref(),
                    effort: agent.effort.as_deref(),
                    started_at: agent.started_at,
                    ended_at: agent.ended_at,
                });
                let ran = Ran {
                    id: &run.item_id,
                    workflow: &run.workflow,
                    status: run.status,
                    started_at: run.started_at,
                    ended_at: run.ended_at,
                };
                Self::new(ran, true, agents, mirrors)
            })
            .collect();
        let known: HashSet<&str> = told.iter().map(|run| run.item_id.as_str()).collect();
        runs.extend(
            held.into_iter()
                .filter(|entry| !known.contains(entry.id.as_str()))
                .filter_map(|entry| Self::of_entry(entry, entry.background, mirrors)),
        );
        runs.reverse();
        runs.sort_by_key(|run| !run.live);
        runs
    }

    pub(crate) fn agents(&self) -> impl Iterator<Item = &RunAgent> {
        self.phases.iter().flat_map(|phase| &phase.agents)
    }

    pub(crate) fn since(&self) -> Option<u64> {
        self.started_at.filter(|_| self.live)
    }

    pub(crate) fn ran(&self) -> Option<u64> {
        Some(self.ended_at?.saturating_sub(self.started_at?))
    }
}

pub(crate) fn elapsed(
    id: SharedString,
    since: Option<u64>,
    ran: Option<u64>,
    store: &Entity<WorkspaceStore>,
    cx: &App,
) -> Option<AnyElement> {
    if let Some(ran) = ran {
        return Some(fade_text(crate::chat::format_elapsed_seconds(ran)).into_any_element());
    }
    let since = store.read(cx).host_moment_here(since?);
    Some(
        crate::widgets::clock::Clock::since(id, since, |elapsed| {
            crate::chat::format_elapsed_seconds(elapsed).into()
        })
        .into_any_element(),
    )
}

use super::*;
use tcode_core::settlement::{AgentDelivery, AgentExecution};
use tcode_protocol::{
    AgentStatus, BackgroundActivity, BackgroundTaskStatus, NativeSubagentStatus, ThreadWakes,
    WorkflowRunStatus,
};

pub(crate) struct DomainDiff {
    subscriptions: HashSet<Topic>,
    index: IndexSnapshot,
    summary_revisions: [u64; 7],
    residents_seen: u64,
    space_indexes: HashMap<String, IndexSnapshot>,
    settings: Settings,
    providers: Option<ProvidersStatus>,
    providers_revisions: [u64; 3],
    git_status: HashMap<String, GitStatusStatus>,
    session_statuses: HashMap<String, SessionStatus>,
    session_plans: HashMap<String, SessionPlan>,
}

impl DomainDiff {
    pub(crate) fn new(state: &AppState) -> Self {
        Self {
            subscriptions: state.subscriptions.clone(),
            index: if state.subscriptions.contains(&Topic::Index) {
                state.index_snapshot()
            } else {
                IndexSnapshot {
                    summary: IndexSummary::default(),
                    sessions: Vec::new(),
                    projects: state.projects.clone(),
                }
            },
            summary_revisions: state.index_summary_revisions(),
            residents_seen: revisioned::upcoming_revision(),
            space_indexes: HashMap::new(),
            settings: state.settings_snapshot(),
            providers: state
                .subscriptions
                .contains(&Topic::Providers)
                .then(|| state.providers_status_snapshot()),
            providers_revisions: state.providers_revisions(),
            git_status: HashMap::new(),
            session_statuses: state.subscribed_session_status_snapshots(),
            session_plans: state.subscribed_session_plan_snapshots(),
        }
    }

    pub(crate) fn emit_changes(&mut self, state: &mut AppState, cx: &mut HostCx) {
        let residents_seen = revisioned::upcoming_revision();
        if self.index.projects != state.projects {
            state.space_archives_revision = None;
        }
        state.refresh_space_archives();
        let settings_changed = self.settings != state.settings;
        let summary_revisions = state.index_summary_revisions();
        let sessions_changed = self.summary_revisions[0] != summary_revisions[0];
        let summary_changed = self.summary_revisions != summary_revisions || settings_changed;
        let residents_touched = state
            .residents
            .touched_since(self.residents_seen)
            .next()
            .is_some();
        let drafts_changed =
            residents_touched || self.summary_revisions[1..3] != summary_revisions[1..3];
        let lists = |listed: &[SessionMeta], visible: Option<&HashSet<&str>>| {
            let (threads, drafts) = (
                listed.iter().filter(|meta| meta.draft_text.is_none()),
                listed.iter().filter(|meta| meta.draft_text.is_some()),
            );
            let in_scope = |meta: &&SessionMeta| in_projects(meta, visible);
            (!sessions_changed
                || threads.eq(state
                    .sessions
                    .iter()
                    .filter(|meta| meta.archived_at.is_none())
                    .filter(in_scope)))
                && (!drafts_changed || drafts.eq(state.listed_drafts().filter(in_scope)))
        };
        let emit_events = |topic: &Topic, events: Vec<ServerEvent>, cx: &mut HostCx| {
            for event in events {
                cx.emit_domain(topic.clone(), event);
            }
        };
        if state.subscriptions.contains(&Topic::Index) {
            if !self.subscriptions.contains(&Topic::Index) {
                self.index = state.index_snapshot();
            } else if self.index.projects != state.projects || !lists(&self.index.sessions, None) {
                let index = state.index_snapshot();
                emit_events(
                    &Topic::Index,
                    index_changes(&self.index, &index, |s| state.baseline_summary(s)),
                    cx,
                );
                self.index = index;
            } else if summary_changed
                || (residents_touched && !self.update_touched_activity(state, cx))
            {
                let summary = state.index_summary_for(None, &state.projects);
                emit_events(
                    &Topic::Index,
                    index_summary_changes(&self.index.summary, &summary, |s| {
                        state.baseline_summary(s)
                    }),
                    cx,
                );
                self.index.summary = summary;
            } else {
                #[cfg(debug_assertions)]
                assert_eq!(
                    self.index.summary,
                    state.index_summary_for(None, &state.projects),
                    "index summary inputs changed without a revision"
                );
            }
        } else {
            if self.subscriptions.contains(&Topic::Index) {
                self.index.sessions = Vec::new();
                self.index.summary = IndexSummary::default();
            }
            if self.index.projects != state.projects {
                self.index.projects.clone_from(&state.projects);
            }
        }

        self.space_indexes.retain(|id, _| {
            state.subscriptions.contains(&Topic::SpaceIndex {
                space_id: id.clone(),
            })
        });
        for (id, projects) in &state.space_scopes {
            let topic = Topic::SpaceIndex {
                space_id: id.clone(),
            };
            if !state.subscriptions.contains(&topic) {
                continue;
            }
            let visible_projects: HashSet<_> = state
                .projects
                .iter()
                .filter(|p| projects.contains(&p.id))
                .map(|p| p.id.as_str())
                .collect();
            if let Some(old) = self.space_indexes.get_mut(id)
                && old
                    .projects
                    .iter()
                    .eq(state.projects.iter().filter(|p| projects.contains(&p.id)))
                && lists(&old.sessions, Some(&visible_projects))
            {
                if summary_changed
                    || residents_touched
                    || old.summary.archived_revision
                        != state
                            .space_archives
                            .get(id)
                            .map_or(0, |archive| archive.revision)
                {
                    let summary = state.index_summary_for(Some(id), &old.projects);
                    emit_events(
                        &topic,
                        index_summary_changes(&old.summary, &summary, |s| {
                            state.baseline_summary(s)
                        }),
                        cx,
                    );
                    old.summary = summary;
                } else {
                    #[cfg(debug_assertions)]
                    assert_eq!(
                        old.summary,
                        state.index_summary_for(Some(id), &old.projects),
                        "scoped index summary inputs changed without a revision"
                    );
                }
                continue;
            }
            let index = state.index_snapshot_for(Some((id, projects)));
            if let Some(old) = self.space_indexes.get(id) {
                emit_events(
                    &topic,
                    index_changes(old, &index, |s| state.baseline_summary(s)),
                    cx,
                );
            }
            self.space_indexes.insert(id.clone(), index);
        }
        if settings_changed {
            let settings = state.settings_snapshot();
            cx.emit_domain(Topic::Settings, settings_change(&self.settings, &settings));
            self.settings = settings;
        }

        let providers_revisions = state.providers_revisions();
        if state.subscriptions.contains(&Topic::Providers) {
            let stale = self.providers.as_ref().is_none_or(|last| {
                settings_changed
                    || self.providers_revisions != providers_revisions
                    || last.acp_registry_error != state.acp_registry_error
                    || last.acp_installing != state.acp_installing_ids()
            });
            if stale {
                let providers = state.providers_status_snapshot();
                if let Some(previous) = self.providers.as_mut()
                    && *previous != providers
                {
                    previous
                        .provider_usage
                        .clone_from(&providers.provider_usage);
                    previous
                        .usage_checking
                        .clone_from(&providers.usage_checking);
                    let event = if *previous == providers {
                        ServerEvent::ProviderUsageChanged {
                            provider_usage: providers.provider_usage.clone(),
                            usage_checking: providers.usage_checking.clone(),
                        }
                    } else {
                        ServerEvent::ProvidersReplaced(Box::new(providers.clone()))
                    };
                    cx.emit_domain(Topic::Providers, event);
                }
                self.providers = Some(providers);
            } else {
                #[cfg(debug_assertions)]
                assert_eq!(
                    self.providers.as_ref(),
                    Some(&state.providers_status_snapshot()),
                    "provider status inputs changed without a revision"
                );
            }
        } else {
            self.providers = None;
        }
        self.providers_revisions = providers_revisions;

        let git_status: HashMap<_, _> = state
            .subscriptions
            .iter()
            .filter_map(|topic| match topic {
                Topic::GitStatus { session_id } => {
                    Some((session_id.clone(), state.git_status_snapshot(session_id)))
                }
                _ => None,
            })
            .collect();
        emit_changed_topics(
            &self.subscriptions,
            &mut self.git_status,
            &git_status,
            |id| Topic::GitStatus {
                session_id: id.to_string(),
            },
            |topic, _, status| {
                cx.emit_domain(topic, ServerEvent::GitStatusReplaced(status.clone()))
            },
        );
        self.git_status = git_status;

        let session_statuses = state.subscribed_session_status_snapshots();
        emit_changed_topics(
            &self.subscriptions,
            &mut self.session_statuses,
            &session_statuses,
            |id| Topic::SessionStatus {
                session_id: id.to_string(),
            },
            |topic, previous, status| {
                let usage_only = previous.is_some_and(|previous| {
                    previous.usage = status.usage;
                    previous.context_window = status.context_window;
                    previous == status
                });
                let event = if usage_only {
                    ServerEvent::SessionUsageChanged {
                        usage: status.usage,
                        context_window: status.context_window,
                    }
                } else {
                    ServerEvent::SessionStatusReplaced(Box::new(status.clone()))
                };
                cx.emit_domain(topic, event);
            },
        );
        self.session_statuses = session_statuses;
        let session_plans = state.subscribed_session_plan_snapshots();
        emit_changed_topics(
            &self.subscriptions,
            &mut self.session_plans,
            &session_plans,
            |id| Topic::SessionPlan {
                session_id: id.to_string(),
            },
            |topic, _, plan| cx.emit_domain(topic, ServerEvent::SessionPlanReplaced(plan.clone())),
        );
        self.session_plans = session_plans;
        self.summary_revisions = summary_revisions;
        self.residents_seen = residents_seen;
        self.subscriptions.clone_from(&state.subscriptions);
    }

    fn update_touched_activity(&mut self, state: &AppState, cx: &mut HostCx) -> bool {
        let Some(activity) =
            state.touched_activity(state.residents.touched_since(self.residents_seen))
        else {
            return false;
        };
        let upserts: HashMap<_, _> = activity
            .into_iter()
            .filter(|(id, activity)| self.index.summary.activity.get(id) != Some(activity))
            .collect();
        if !upserts.is_empty() {
            self.index.summary.activity.extend(
                upserts
                    .iter()
                    .map(|(id, activity)| (id.clone(), activity.clone())),
            );
            cx.emit_domain(
                Topic::Index,
                ServerEvent::IndexActivitiesChanged {
                    upserts,
                    removed: Vec::new(),
                },
            );
        }
        #[cfg(debug_assertions)]
        assert_eq!(
            self.index.summary,
            state.index_summary_for(None, &state.projects),
            "a resident borrowed alone moved the index summary beyond its activity"
        );
        true
    }
}

fn running_options(
    session: &ActiveSession,
    descriptors: &[OptionDescriptor],
) -> (Vec<OptionSelection>, Vec<String>) {
    let find = |selections: &[OptionSelection], id: &str| {
        selections
            .iter()
            .find(|selection| selection.id == id)
            .cloned()
    };
    let idle = matches!(session.runtime, Runtime::Idle);
    let mut running = if idle {
        session.meta.option_selections.clone()
    } else {
        Vec::new()
    };
    let mut unconfirmed = Vec::new();
    let confirmed = session.meta.provider.caps().confirmed_options;
    for descriptor in descriptors {
        let (id, default) = match descriptor {
            OptionDescriptor::Select {
                id, default_value, ..
            } => (id, default_value.clone().map(serde_json::Value::String)),
            OptionDescriptor::Boolean {
                id, default_value, ..
            } => (id, Some(serde_json::Value::Bool(*default_value))),
        };
        if idle {
            if find(&session.meta.option_selections, id).is_none()
                && let Some(value) = default
            {
                running.push(OptionSelection {
                    id: id.clone(),
                    value,
                });
            }
            continue;
        }
        let reported = confirmed
            .supports(id)
            .then(|| find(&session.confirmed_option_selections, id));
        match reported {
            Some(Some(selection)) if !selection.value.is_null() => running.push(selection),
            Some(None) => {}
            _ => {
                unconfirmed.push(id.clone());
                running.extend(find(&session.live_option_selections, id));
            }
        }
    }
    (running, unconfirmed)
}

fn running_model(session: &ActiveSession) -> (Option<String>, bool) {
    if matches!(session.runtime, Runtime::Idle) {
        return (session.meta.model.clone(), false);
    }
    match &session.confirmed_model {
        Some(Some(model)) => (Some(model.clone()), false),
        Some(None) => (session.live_model.clone(), true),
        None => (None, false),
    }
}

fn in_projects(meta: &SessionMeta, projects: Option<&HashSet<&str>>) -> bool {
    projects.is_none_or(|ids| {
        meta.project_id
            .as_deref()
            .is_some_and(|id| ids.contains(id))
    })
}

fn emit_changed_topics<V: PartialEq>(
    previous_subs: &HashSet<Topic>,
    old: &mut HashMap<String, V>,
    new: &HashMap<String, V>,
    topic: impl Fn(&str) -> Topic,
    mut emit: impl FnMut(Topic, Option<&mut V>, &V),
) {
    let mut changed: Vec<_> = new
        .iter()
        .filter_map(|(id, val)| {
            let key = topic(id);
            (previous_subs.contains(&key) && old.get(id) != Some(val)).then_some((id.clone(), key))
        })
        .collect();
    changed.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
    for (id, topic) in changed {
        emit(topic, old.get_mut(&id), &new[&id]);
    }
}

fn index_changes(
    old: &IndexSnapshot,
    new: &IndexSnapshot,
    baseline: impl FnOnce(IndexSummary) -> IndexSummary,
) -> Vec<ServerEvent> {
    let mut events = Vec::new();
    let old_projects: HashMap<_, _> = old.projects.iter().map(|p| (p.id.as_str(), p)).collect();
    let new_projects: HashSet<_> = new.projects.iter().map(|p| p.id.as_str()).collect();
    for project in &new.projects {
        if old_projects.get(project.id.as_str()) != Some(&project) {
            events.push(ServerEvent::IndexUpsertProject(project.clone()));
        }
    }
    let old_sessions: HashMap<_, _> = old.sessions.iter().map(|m| (m.id.as_str(), m)).collect();
    let new_sessions: HashSet<_> = new.sessions.iter().map(|m| m.id.as_str()).collect();
    for meta in &new.sessions {
        if old_sessions.get(meta.id.as_str()) != Some(&meta) {
            events.push(ServerEvent::IndexUpsertSession(Box::new(meta.clone())));
        }
    }
    for project in &old.projects {
        if !new_projects.contains(project.id.as_str()) {
            events.push(ServerEvent::IndexRemoveProject {
                project_id: project.id.clone(),
            });
        }
    }
    for meta in &old.sessions {
        if !new_sessions.contains(meta.id.as_str()) {
            events.push(ServerEvent::IndexRemoveSession {
                session_id: meta.id.clone(),
            });
        }
    }
    events.extend(index_summary_changes(&old.summary, &new.summary, baseline));
    events
}

fn index_summary_changes(
    old: &IndexSummary,
    new: &IndexSummary,
    baseline: impl FnOnce(IndexSummary) -> IndexSummary,
) -> Vec<ServerEvent> {
    let mut events = Vec::new();
    if old.activity != new.activity {
        events.push(ServerEvent::IndexActivitiesChanged {
            upserts: new
                .activity
                .iter()
                .filter(|(id, value)| old.activity.get(*id) != Some(*value))
                .map(|(id, value)| (id.clone(), value.clone()))
                .collect(),
            removed: old
                .activity
                .keys()
                .filter(|id| !new.activity.contains_key(*id))
                .cloned()
                .collect(),
        });
    }
    let IndexSummary {
        activity: _,
        title_generating,
        archived_counts,
        settled_counts,
        outside_updated_at,
        worktree_shared,
        archived_revision,
    } = new;
    if old.title_generating != *title_generating
        || old.archived_counts != *archived_counts
        || old.settled_counts != *settled_counts
        || old.outside_updated_at != *outside_updated_at
        || old.worktree_shared != *worktree_shared
        || old.archived_revision != *archived_revision
    {
        events.push(ServerEvent::IndexSummaryReplaced(baseline(new.clone())));
    }
    events
}

fn settings_change(old: &Settings, new: &Settings) -> ServerEvent {
    let only_visits = Settings {
        last_visited: new.last_visited.clone(),
        ..old.clone()
    } == *new
        && old
            .last_visited
            .keys()
            .all(|id| new.last_visited.contains_key(id));
    if !only_visits {
        return ServerEvent::SettingsReplaced(new.clone());
    }
    ServerEvent::LastVisitedChanged(
        new.last_visited
            .iter()
            .filter(|(id, at)| old.last_visited.get(*id) != Some(at))
            .map(|(id, at)| (id.clone(), *at))
            .collect(),
    )
}

pub(super) struct ActivityProjection<'a> {
    state: &'a AppState,
    children: &'a HashMap<String, Vec<usize>>,
    holding: std::cell::RefCell<HashMap<String, bool>>,
}

impl<'a> ActivityProjection<'a> {
    pub(super) fn new(state: &'a AppState) -> Self {
        Self {
            state,
            children: state.sessions.children(),
            holding: std::cell::RefCell::new(HashMap::new()),
        }
    }

    pub(super) fn children_hold(&self, parent_id: &str) -> bool {
        if let Some(holds) = self.holding.borrow().get(parent_id) {
            return *holds;
        }
        self.holding
            .borrow_mut()
            .insert(parent_id.to_owned(), false);
        let holds = self.children.get(parent_id).is_some_and(|children| {
            children.iter().any(|index| {
                let child = &self.state.sessions[*index];
                match self.agent_status(child) {
                    Some(status) => status.delivery.holds_parent(),
                    None => {
                        self.state.resident(&child.id).is_some_and(|session| {
                            session.is_unfinished() || session.timeline.turn_running
                        }) || self.children_hold(&child.id)
                    }
                }
            })
        });
        self.holding
            .borrow_mut()
            .insert(parent_id.to_owned(), holds);
        holds
    }

    fn agents_of(&self, parent_id: &str, background: &[BackgroundTaskStatus]) -> (u32, u32) {
        let (mut running, mut unsettled) = (0, 0);
        for index in self.children.get(parent_id).into_iter().flatten() {
            let child = &self.state.sessions[*index];
            match self.agent_status(child).map(|status| status.delivery) {
                Some(AgentDelivery::Running) => running += 1,
                Some(AgentDelivery::AwaitingSettle) => unsettled += 1,
                Some(_) => {}
                None => {
                    let in_background = [&child.native_subagent, &child.workflow_run]
                        .into_iter()
                        .flatten()
                        .any(|spawn| {
                            background
                                .iter()
                                .any(|task| task.task.item_id.as_ref() == Some(spawn))
                        });
                    let runs = self.state.resident(&child.id).is_some_and(|session| {
                        session.is_unfinished() || session.timeline.turn_running
                    }) || self.children_hold(&child.id);
                    if runs && !in_background {
                        running += 1;
                    }
                }
            }
        }
        (running, unsettled)
    }

    pub(super) fn agent_status(&self, meta: &SessionMeta) -> Option<AgentStatus> {
        if !meta.has_lead() {
            return None;
        }
        let resident = self.state.resident(&meta.id);
        let activity = self.state.thread_activity.get(&meta.id);
        let asking = resident.is_some_and(|session| {
            let (approvals, input) = self.state.open_requests(&meta.id, session);
            !approvals.is_empty() || input.is_some()
        });
        let execution = if asking {
            AgentExecution::Waiting
        } else if resident.is_some_and(|session| {
            session.has_in_flight_work() || (!session.queue.is_empty() && !session.queue_stranded())
        }) {
            AgentExecution::Working
        } else if resident.is_some_and(|session| session.background_work() > 0)
            || self.children_hold(&meta.id)
        {
            AgentExecution::Background
        } else if meta.cancelled_at.is_some() {
            AgentExecution::Cancelled
        } else if activity.is_some_and(|activity| activity.failed) {
            AgentExecution::Failed
        } else if activity.is_some_and(|activity| activity.interrupted) {
            AgentExecution::Interrupted
        } else {
            AgentExecution::Finished
        };
        Some(AgentStatus {
            execution,
            delivery: AgentDelivery::of(meta, execution),
            report: meta.report(),
            run_started_at: activity.and_then(|activity| activity.last_run_started_at),
            run_completed_at: activity.and_then(|activity| activity.last_run_completed_at),
        })
    }

    pub(super) fn session_activity(
        &self,
        meta: &SessionMeta,
        resident: Option<&ActiveSession>,
    ) -> SessionActivity {
        let (approvals, input) = resident.map_or((&[][..], None), |session| {
            self.state.open_requests(&meta.id, session)
        });
        let working = resident.is_some_and(|session| {
            session.has_in_flight_work()
                || (meta.native_subagent.is_some() && session.timeline.turn_running)
                || (!session.queue_stranded()
                    && session
                        .queue
                        .iter()
                        .any(|message| message.origin == MessageOrigin::Human))
        });
        let tasks = resident.map_or_else(Vec::new, |session| self.state.background_rows(session));
        let running = resident.is_some_and(ActiveSession::runs);
        let (agents, unsettled) = self.agents_of(&meta.id, &tasks);
        SessionActivity {
            working,
            turn_running: resident.is_some_and(|session| {
                session.turn_in_flight && session.timeline.turn_retry.is_none()
            }),
            background: BackgroundActivity {
                tasks: resident.map_or(0, |session| {
                    tasks.len().max(session.background_work()) as u32
                }),
                agents,
            },
            unsettled,
            wakes: ThreadWakes {
                pull_requests: if meta.pull_request_watches_paused {
                    Vec::new()
                } else {
                    tcode_core::pull_request::watched(&meta.pull_requests)
                        .map(|link| link.key.clone())
                        .collect()
                },
                scheduled_at: resident
                    .into_iter()
                    .flat_map(|session| &session.queue)
                    .filter_map(|message| message.not_before)
                    .filter_map(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map(|duration| duration.as_secs())
                    .min(),
                notify: meta
                    .control_watches
                    .iter()
                    .flat_map(|watch| &watch.thread_ids)
                    .collect::<HashSet<_>>()
                    .len() as u32,
                harness: meta.pending_wakes(running).count() as u32,
                harness_at: meta
                    .pending_wakes(running)
                    .filter_map(|wake| wake.next_at)
                    .min()
                    .map(|at| at / 1000),
            },
            waiting_for_approval: !approvals.is_empty(),
            waiting_for_input: input.is_some(),
            asking: self.state.subagents_asking(&meta.id, approvals, input),
            settle_blocked: self.state.settle_thread_busy(&meta.id),
            failed: self
                .state
                .thread_activity
                .get(&meta.id)
                .is_some_and(|activity| activity.failed),
            unread: self.state.session_unread(meta),
            last_activity_at: self
                .state
                .thread_activity
                .get(&meta.id)
                .and_then(|activity| activity.last_activity_at()),
            fork: AppState::session_fork_availability(meta, resident),
            agent: self.agent_status(meta),
            latest_activity: resident
                .filter(|_| working)
                .and_then(|session| session.timeline.latest_activity()),
            held_messages: self.state.held_messages(&meta.id, resident),
        }
    }
}

impl AppState {
    fn background_rows(&self, session: &ActiveSession) -> Vec<BackgroundTaskStatus> {
        let mut rows = session.background_statuses();
        rows.extend(super::tcode_plugins::terminal::run_rows(
            self,
            &session.meta,
        ));
        rows
    }

    fn providers_revisions(&self) -> [u64; 3] {
        [
            self.providers.revision(),
            self.acp_registry.revision(),
            self.plugin_catalogs.revision(),
        ]
    }

    fn touched_activity<'a>(
        &self,
        touched: impl Iterator<Item = &'a str>,
    ) -> Option<HashMap<String, SessionActivity>> {
        let projection = ActivityProjection::new(self);
        let mut activity = HashMap::new();
        for id in touched {
            let mut next = Some(id);
            while let Some(id) = next {
                if activity.contains_key(id) {
                    break;
                }
                let meta = self.sessions.by_id(id)?;
                if meta.archived_at.is_some() {
                    return None;
                }
                let resident = self.resident(id);
                activity.insert(
                    id.to_owned(),
                    projection.session_activity(resident.map_or(meta, |s| &s.meta), resident),
                );
                next = meta.parent_session_id.as_deref();
            }
        }
        Some(activity)
    }

    fn index_summary_revisions(&self) -> [u64; 7] {
        [
            self.sessions.revision(),
            self.residents.live.revision(),
            self.residents.parked.revision(),
            self.thread_activity.revision(),
            self.title_generating.revision(),
            self.approvals.revision(),
            self.archived_revision,
        ]
    }

    pub fn index_snapshot(&self) -> IndexSnapshot {
        self.index_snapshot_for(None)
    }

    fn in_index(&self, meta: &SessionMeta) -> bool {
        tcode_core::thread_sort::in_index(meta, |id| self.sessions.by_id(id))
    }

    fn index_baseline(&self, mut snapshot: IndexSnapshot) -> IndexSnapshot {
        snapshot.sessions.retain(|meta| self.in_index(meta));
        snapshot.summary = self.baseline_summary(snapshot.summary);
        snapshot
    }

    fn note_outside_index(&self, summary: &mut IndexSummary, meta: &SessionMeta) {
        if let Some(project_id) = &meta.project_id
            && !self.in_index(meta)
        {
            let latest = summary
                .outside_updated_at
                .entry(project_id.clone())
                .or_default();
            *latest = (*latest).max(meta.updated_at);
        }
    }

    fn baseline_summary(&self, mut summary: IndexSummary) -> IndexSummary {
        let drafts: HashSet<&str> = self.listed_drafts().map(|meta| meta.id.as_str()).collect();
        let carried = |id: &String| match self.sessions.by_id(id) {
            Some(meta) => self.in_index(meta),
            None => drafts.contains(id.as_str()),
        };
        summary.activity.retain(|id, _| carried(id));
        summary.worktree_shared.retain(carried);
        summary
    }

    pub(crate) fn settled_sessions(
        &self,
        principal: &tcode_protocol::Principal,
        scope: &tcode_protocol::SettledScope,
        before: Option<&tcode_protocol::SettledCursor>,
        limit: usize,
    ) -> tcode_protocol::SessionPage {
        use tcode_core::thread_sort::settled_rank;
        let before = before.map(|cursor| (std::cmp::Reverse(cursor.at), cursor.id.as_str()));
        let mut settled: Vec<_> = self
            .settled_roster(principal)
            .filter(|meta| scope.holds(meta.project_id.as_deref()))
            .filter(|meta| before.is_none_or(|before| settled_rank(meta) > before))
            .collect();
        settled.sort_unstable_by_key(|meta| settled_rank(meta));
        settled.truncate(limit);
        self.session_page(settled)
    }

    fn settled_roster<'a>(
        &'a self,
        principal: &'a tcode_protocol::Principal,
    ) -> impl Iterator<Item = &'a SessionMeta> {
        let allowed = Self::principal_projects(principal);
        self.sessions
            .iter()
            .filter(|meta| tcode_core::thread_sort::in_roster(meta) && meta.is_settled())
            .filter(move |meta| {
                allowed.is_none_or(|projects| {
                    meta.project_id
                        .as_ref()
                        .is_some_and(|id| projects.contains(id))
                })
            })
    }

    pub(crate) fn find_settled_sessions(
        &self,
        principal: &tcode_protocol::Principal,
        query: &str,
        limit: usize,
    ) -> tcode_protocol::SessionPage {
        use tcode_core::thread_sort::settled_rank;
        let mut found: Vec<_> = self
            .settled_roster(principal)
            .filter_map(|meta| Some((tcode_core::fuzzy::fuzzy_score(query, &meta.title)?, meta)))
            .collect();
        found.sort_unstable_by_key(|(score, meta)| (std::cmp::Reverse(*score), settled_rank(meta)));
        found.truncate(limit);
        self.session_page(found.into_iter().map(|(_, meta)| meta).collect())
    }

    pub(crate) fn thread_family(
        &self,
        principal: &tcode_protocol::Principal,
        session_id: &str,
    ) -> Option<tcode_protocol::SessionPage> {
        let meta = self.sessions.by_id(session_id)?;
        let lead = tcode_core::thread_sort::lead(meta, |id| self.sessions.by_id(id));
        if lead.archived_at.is_some()
            || Self::principal_projects(principal).is_some_and(|projects| {
                !lead
                    .project_id
                    .as_ref()
                    .is_some_and(|id| projects.contains(id))
            })
        {
            return None;
        }
        let children = self.sessions.children();
        let mut family = vec![lead];
        let mut next = 0;
        while let Some(parent) = family.get(next) {
            next += 1;
            let started = children.get(&parent.id).into_iter().flatten();
            family.extend(started.map(|index| &self.sessions[*index]));
        }
        Some(self.session_page(family))
    }

    fn principal_projects(principal: &tcode_protocol::Principal) -> Option<&Vec<String>> {
        match principal {
            tcode_protocol::Principal::Space { project_ids, .. } => Some(project_ids),
            _ => None,
        }
    }

    fn session_page(&self, sessions: Vec<&SessionMeta>) -> tcode_protocol::SessionPage {
        let projection = ActivityProjection::new(self);
        let sharing = std::cell::OnceCell::new();
        let mut page = tcode_protocol::SessionPage::default();
        for meta in sessions {
            let resident = self.resident(&meta.id);
            let meta = resident.map_or(meta, |session| &session.meta);
            page.activity
                .insert(meta.id.clone(), projection.session_activity(meta, resident));
            if meta.worktree.is_some()
                && sharing
                    .get_or_init(|| self.worktree_sharing())
                    .is_shared(meta)
            {
                page.worktree_shared.insert(meta.id.clone());
            }
            page.sessions.push(reach::published(meta));
        }
        page
    }

    fn index_snapshot_for(&self, space: Option<(&str, &BTreeSet<String>)>) -> IndexSnapshot {
        let projects = match space {
            Some((_, ids)) => self.space_projects(ids),
            None => self.projects.clone(),
        };
        let summary = self.index_summary_for(space.map(|(id, _)| id), &projects);
        let ids: Option<HashSet<&str>> =
            space.map(|_| projects.iter().map(|p| p.id.as_str()).collect());
        let sessions = self
            .sessions
            .iter()
            .filter(|meta| meta.archived_at.is_none())
            .chain(self.listed_drafts())
            .filter(|meta| in_projects(meta, ids.as_ref()))
            .map(reach::published)
            .collect();
        IndexSnapshot {
            summary,
            sessions,
            projects,
        }
    }

    fn index_summary_for(&self, space_id: Option<&str>, projects: &[Project]) -> IndexSummary {
        let activity = ActivityProjection::new(self);
        let ids: Option<HashSet<&str>> =
            space_id.map(|_| projects.iter().map(|p| p.id.as_str()).collect());
        let in_scope = |meta: &SessionMeta| in_projects(meta, ids.as_ref());
        let mut summary = IndexSummary {
            title_generating: if space_id.is_none() {
                self.title_generating.keys().cloned().collect()
            } else {
                Default::default()
            },
            archived_revision: space_id.map_or(self.archived_revision, |id| {
                self.space_archives
                    .get(id)
                    .map_or(0, |archive| archive.revision)
            }),
            ..IndexSummary::default()
        };
        let metas: Vec<_> = self.sessions.iter().filter(|meta| in_scope(meta)).collect();
        let residents: Vec<_> = self
            .residents
            .ids()
            .filter_map(|id| self.resident(id))
            .filter(|session| in_scope(&session.meta))
            .collect();
        for meta in &metas {
            if meta.archived_at.is_none() {
                self.note_outside_index(&mut summary, meta);
            }
            let counts = if meta.archived_at.is_some() {
                &mut summary.archived_counts
            } else if meta.is_settled() && tcode_core::thread_sort::in_roster(meta) {
                &mut summary.settled_counts
            } else {
                continue;
            };
            if let Some(project_id) = &meta.project_id {
                *counts.entry(project_id.clone()).or_default() += 1;
            }
        }
        let sharing = std::cell::OnceCell::new();
        let mut seen = HashSet::with_capacity(metas.len() + residents.len());
        for meta in metas
            .iter()
            .copied()
            .chain(residents.iter().map(|session| &session.meta))
        {
            if meta.archived_at.is_some() || !seen.insert(meta.id.as_str()) {
                continue;
            }
            let resident = self.resident(&meta.id);
            summary.activity.insert(
                meta.id.clone(),
                activity.session_activity(resident.map_or(meta, |s| &s.meta), resident),
            );
            if space_id.is_some() && self.title_generating.contains_key(&meta.id) {
                summary.title_generating.insert(meta.id.clone());
            }
            if meta.worktree.is_some()
                && sharing
                    .get_or_init(|| {
                        WorktreeSharing::new(
                            metas
                                .iter()
                                .copied()
                                .chain(residents.iter().map(|s| &s.meta)),
                        )
                    })
                    .is_shared(meta)
            {
                summary.worktree_shared.insert(meta.id.clone());
            }
        }
        summary
    }

    fn space_projects(&self, ids: &BTreeSet<String>) -> Vec<Project> {
        self.projects
            .iter()
            .filter(|p| ids.contains(&p.id))
            .cloned()
            .collect()
    }

    pub(crate) fn refresh_space_archives(&mut self) {
        if self.space_archives_revision == Some(self.archived_revision) {
            return;
        }
        self.space_archives_revision = Some(self.archived_revision);
        for (id, projects) in &self.space_scopes {
            let mut archive = self.archived_sessions_for(Some(projects));
            if let Some(old) = self.space_archives.get(id) {
                archive.revision = old.revision
                    + u64::from(
                        old.sessions != archive.sessions
                            || old.worktree_shared != archive.worktree_shared,
                    );
            } else {
                archive.revision = self
                    .space_archive_revisions
                    .get(id)
                    .map_or(0, |revision| revision + 1);
            }
            self.space_archives.insert(id.clone(), archive);
        }
    }

    pub(crate) fn scoped_archived_sessions(
        &self,
        principal: &tcode_protocol::Principal,
    ) -> ArchivedSessions {
        match principal {
            tcode_protocol::Principal::Full | tcode_protocol::Principal::Viewer { .. } => {
                self.archived_sessions()
            }
            tcode_protocol::Principal::Machine { .. } => ArchivedSessions {
                sessions: Vec::new(),
                worktree_shared: HashSet::new(),
                revision: self.archived_revision,
            },
            tcode_protocol::Principal::Space {
                space_id,
                project_ids,
                ..
            } => self
                .space_archives
                .get(space_id)
                .cloned()
                .unwrap_or_else(|| {
                    self.archived_sessions_for(Some(&project_ids.iter().cloned().collect()))
                }),
        }
    }

    fn archived_sessions_for(&self, project_ids: Option<&BTreeSet<String>>) -> ArchivedSessions {
        let projects = project_ids.map(|ids| self.space_projects(ids));
        let ids: Option<HashSet<&str>> = projects
            .as_ref()
            .map(|projects| projects.iter().map(|p| p.id.as_str()).collect());
        let in_scope = |meta: &SessionMeta| in_projects(meta, ids.as_ref());
        let metas: Vec<_> = self.sessions.iter().filter(|meta| in_scope(meta)).collect();
        let residents = self
            .residents
            .ids()
            .filter_map(|id| self.resident(id))
            .filter(|s| in_scope(&s.meta));
        let sharing = WorktreeSharing::new(metas.iter().copied().chain(residents.map(|s| &s.meta)));
        let mut sessions: Vec<_> = metas
            .into_iter()
            .filter(|m| m.archived_at.is_some())
            .map(reach::published)
            .collect();
        sessions.sort_by(|a, b| {
            b.archived_at
                .cmp(&a.archived_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        let worktree_shared = sessions
            .iter()
            .filter(|m| sharing.is_shared(m))
            .map(|m| m.id.clone())
            .collect();
        ArchivedSessions {
            sessions,
            worktree_shared,
            revision: if project_ids.is_some() {
                0
            } else {
                self.archived_revision
            },
        }
    }

    pub(super) fn scoped_provider_choices(
        &self,
        policy: &tcode_protocol::SpacePolicy,
    ) -> Vec<tcode_protocol::ScopedProviderChoice> {
        ProviderKind::NATIVE
            .into_iter()
            .chain([ProviderKind::Acp])
            .filter(|kind| policy.allows_provider(*kind))
            .flat_map(|kind| {
                self.settings
                    .profiles_for_kind(kind)
                    .into_iter()
                    .filter(|profile| profile.settings.enabled)
                    .filter_map(move |profile| {
                        let access = policy.agent(&profile.id)?;
                        let mut models = self.profile_models(&profile);
                        models.retain(|model| !profile.settings.hidden_models.contains(&model.id));
                        models.retain(|model| access.allows_model(Some(&model.id)));
                        if models.is_empty() && !access.allows_model(None) {
                            return None;
                        }
                        Some(tcode_protocol::ScopedProviderChoice {
                            provider: kind,
                            name: self.settings.profile_display_name(&profile.id),
                            profile_id: Some(profile.id),
                            models,
                        })
                    })
            })
            .collect()
    }

    fn scope_snapshot(&self, principal: &tcode_protocol::Principal) -> tcode_protocol::Scope {
        match principal {
            tcode_protocol::Principal::Full
            | tcode_protocol::Principal::Viewer { .. }
            | tcode_protocol::Principal::Machine { .. } => tcode_protocol::Scope::Full,
            tcode_protocol::Principal::Space {
                space_id,
                space_name,
                project_ids,
                policy,
                ..
            } => tcode_protocol::Scope::Space {
                space_id: space_id.clone(),
                space_name: space_name.clone(),
                projects: self.space_projects(&project_ids.iter().cloned().collect()),
                providers: self.scoped_provider_choices(policy),
                policy: policy.clone(),
            },
        }
    }

    pub fn archived_sessions(&self) -> ArchivedSessions {
        self.archived_sessions_for(None)
    }

    pub(super) fn archived_sharing_affected(&self, other: &SessionMeta) -> bool {
        self.sessions
            .iter()
            .any(|meta| meta.archived_at.is_some() && meta.shares_worktree_with(other))
    }

    pub(super) fn worktree_sharing(&self) -> WorktreeSharing<'_> {
        WorktreeSharing::new(
            self.sessions
                .iter()
                .chain(self.residents.live.values().map(|session| &session.meta)),
        )
    }

    pub fn settings_snapshot(&self) -> Settings {
        self.settings.clone()
    }

    pub fn providers_status_snapshot(&self) -> ProvidersStatus {
        let mut status = self.providers.status_snapshot(
            self.acp_marketplace_items(),
            self.acp_registry_error.clone(),
            self.acp_registry.is_some(),
            self.acp_installing_ids(),
            self.provider_plugin_catalogs(),
        );
        self.flag_shared_credentials(&mut status.provider_snapshots);
        status.harnesses = self.harness_descriptions();
        status.tcode_plugins = self.tcode_plugin_states();
        status
    }

    pub fn git_status_snapshot(&self, session_id: &str) -> GitStatusStatus {
        let read = self.git_status.get(session_id);
        GitStatusStatus {
            status: read.and_then(|read| read.as_ref().ok()).cloned(),
            error: read.and_then(|read| read.as_ref().err()).cloned(),
            busy: self.git_busy.contains(session_id),
        }
    }

    pub(crate) fn sync_terminal_handles(&self) {
        self.terminal_registry.replace_from(
            self.residents
                .live
                .values()
                .map(|session| &session.terminal_workspace)
                .chain(self.terminal_workspaces.values()),
        );
    }

    pub(crate) fn subscription_snapshot(
        &mut self,
        subscription: &tcode_protocol::Subscription,
        principal: &tcode_protocol::Principal,
        now_ms: u64,
    ) -> Option<EventEnvelope> {
        let topic = &subscription.topic;
        let event = match topic {
            Topic::Scope => ServerEvent::ScopeSnapshot {
                scope: self.scope_snapshot(principal),
                host_unix_ms: now_ms,
                view_only: matches!(principal, tcode_protocol::Principal::Viewer { .. }),
                home: self.user_directories().home.clone(),
            },
            Topic::SpaceIndex { space_id } => {
                let ids = self.space_scopes.get(space_id);
                let empty = BTreeSet::new();
                ServerEvent::IndexSnapshot(self.index_baseline(
                    self.index_snapshot_for(Some((space_id, ids.unwrap_or(&empty)))),
                ))
            }
            Topic::Index => ServerEvent::IndexSnapshot(self.index_baseline(self.index_snapshot())),
            Topic::Settings => ServerEvent::SettingsSnapshot(self.settings_snapshot()),
            Topic::Providers => {
                ServerEvent::ProvidersReplaced(Box::new(self.providers_status_snapshot()))
            }
            Topic::GitStatus { session_id } => {
                ServerEvent::GitStatusReplaced(self.git_status_snapshot(session_id))
            }
            Topic::SessionStatus { session_id } => ServerEvent::SessionStatusReplaced(Box::new(
                self.session_status_snapshot(session_id)?,
            )),
            Topic::SessionPlan { session_id } => {
                ServerEvent::SessionPlanReplaced(self.session_plan_snapshot(session_id)?)
            }
            Topic::SessionEvents { .. } => return None,
            Topic::CommandOutput { .. } => return None,
            Topic::RuntimeEvents => return None,
            Topic::Preview { client } => {
                ServerEvent::PreviewRenderingReplaced(self.preview_rendering_snapshot(client))
            }
            Topic::PreviewSession { session_id } => {
                ServerEvent::PreviewSessionReplaced(self.preview_session_snapshot(session_id))
            }
            Topic::DevServers { session_id } => {
                ServerEvent::DevServersReplaced(self.dev_servers_snapshot(session_id)?)
            }
            Topic::Hosting | Topic::Dictation { .. } => return None,
            Topic::SpeechModel => ServerEvent::SpeechModelReplaced(self.speech_model_status()),
            Topic::StorageMigration => {
                ServerEvent::StorageMigrationReplaced(self.storage_migration.clone())
            }
            Topic::DiskUsage => ServerEvent::DiskUsageReplaced(self.disk_usage.clone()),
            Topic::ProjectMoves => ServerEvent::ProjectMovesReplaced(self.project_moves_snapshot()),
            Topic::ProjectClones => ServerEvent::ProjectClonesReplaced(self.project_clones()),
            Topic::ExternalImport { project_id } => ServerEvent::ExternalImportStatusReplaced {
                project_id: project_id.clone(),
                status: self.external_imports.get(project_id).cloned(),
            },
            Topic::Terminal { terminal_id } => ServerEvent::TerminalFrame {
                terminal_id: *terminal_id,
                frame: Box::new(self.terminal_frame(*terminal_id)?),
            },
        };
        let event = match (subscription.known_index.as_ref(), event) {
            (Some(known), ServerEvent::IndexSnapshot(snapshot))
                if tcode_protocol::index_fingerprint(
                    &snapshot.summary,
                    &snapshot.sessions,
                    &snapshot.projects,
                )
                .ok()
                .as_ref()
                    == Some(known) =>
            {
                ServerEvent::IndexUnchanged {
                    fingerprint: known.clone(),
                    archived_revision: snapshot.summary.archived_revision,
                }
            }
            (_, event) => event,
        };
        Some(EventEnvelope {
            request_id: None,
            topic: topic.clone(),
            event,
        })
    }

    pub(super) fn open_requests<'a>(
        &'a self,
        session_id: &str,
        session: &'a ActiveSession,
    ) -> (
        &'a [agent::ApprovalRequest],
        Option<&'a tcode_core::session::PendingUserInput>,
    ) {
        if !session.holds_process() {
            return (&[], None);
        }
        (
            self.approval_requests(session_id),
            session.timeline.pending_user_input.as_ref(),
        )
    }

    fn child_requests(&self, lead_id: &str) -> Vec<tcode_protocol::ChildRequests> {
        let mut children: Vec<_> = self
            .residents
            .ids()
            .filter_map(|id| {
                let child = self.resident(id)?;
                if child.meta.parent_session_id.as_deref() != Some(lead_id) {
                    return None;
                }
                let (approvals, user_input) = self.open_requests(id, child);
                (!approvals.is_empty() || user_input.is_some()).then(|| {
                    tcode_protocol::ChildRequests {
                        child_id: id.to_owned(),
                        approvals: approvals.to_vec(),
                        user_input: user_input.cloned(),
                    }
                })
            })
            .collect();
        children.sort_unstable_by(|a, b| a.child_id.cmp(&b.child_id));
        children
    }

    pub(super) fn agent_status(&self, meta: &SessionMeta) -> Option<AgentStatus> {
        ActivityProjection::new(self).agent_status(meta)
    }

    pub fn session_plan_snapshot(&self, session_id: &str) -> Option<SessionPlan> {
        let timeline = &self.resident(session_id)?.timeline;
        Some(SessionPlan {
            session_id: session_id.to_string(),
            steps: timeline.plan_steps.clone(),
            explanation: timeline.plan_explanation.clone(),
        })
    }

    fn subscribed_session_plan_snapshots(&self) -> HashMap<String, SessionPlan> {
        self.subscriptions
            .iter()
            .filter_map(|topic| match topic {
                Topic::SessionPlan { session_id } => {
                    Some((session_id.clone(), self.session_plan_snapshot(session_id)?))
                }
                _ => None,
            })
            .collect()
    }

    pub fn session_status_snapshot(&self, session_id: &str) -> Option<SessionStatus> {
        self.session_status_with_activity(session_id, &ActivityProjection::new(self))
    }

    pub(super) fn model_option_descriptors(
        &self,
        session: &ActiveSession,
    ) -> Vec<OptionDescriptor> {
        let meta = &session.meta;
        let wire = matches!(
            meta.provider.caps().option_descriptors,
            OptionDescriptors::Wire
        );
        if wire
            && (matches!(session.runtime, Runtime::Live(_)) || !session.provider_options.is_empty())
        {
            return session.provider_options.clone();
        }
        let models = self.models_for(meta.provider);
        let spec = match meta.model.as_deref() {
            Some(model) => models.iter().find(|spec| spec.id == model),
            None if wire => models.iter().find(|spec| spec.is_default),
            None => None,
        };
        spec.map(|spec| spec.options.clone()).unwrap_or_default()
    }

    pub(super) fn default_context_window(&self, session_id: &str) -> Option<u64> {
        let session = self.resident(session_id)?;
        agent::context_window::selected(&self.model_option_descriptors(session), &[])
    }

    fn session_status_with_activity(
        &self,
        session_id: &str,
        activity: &ActivityProjection<'_>,
    ) -> Option<SessionStatus> {
        let session = self.resident(session_id)?;
        let meta = &session.meta;
        let mut provider_option_descriptors = self.model_option_descriptors(session);
        if let Some(descriptor) = permission_control(meta.provider) {
            provider_option_descriptors.push(descriptor);
        }
        for descriptor in &session.provider_options {
            let id = descriptor.id();
            provider_option_descriptors.retain(|existing| existing.id() != id);
            provider_option_descriptors.push(descriptor.clone());
        }
        let (provider_option_selections, provider_option_unconfirmed) =
            running_options(session, &provider_option_descriptors);
        let (running_model, model_unconfirmed) = running_model(session);
        let relay_confirmation = session.meta.pending_relay.as_ref().map(|pending| {
            (
                self.provider_label(pending.from_provider, pending.from_profile.as_deref()),
                self.provider_label(meta.provider, meta.profile_id.as_deref()),
            )
        });
        let (approvals, user_input) = self.open_requests(session_id, session);
        let selected_window =
            agent::context_window::selected(&provider_option_descriptors, &meta.option_selections);
        let context_window = session
            .timeline
            .usage
            .and_then(|usage| usage.context_window)
            .map(|reported| selected_window.map_or(reported, |selected| reported.min(selected)));
        let workspace = self
            .terminals_of(session_id)
            .unwrap_or(&session.terminal_workspace);
        let [terminals, command_terminals] = [true, false].map(|in_drawer| {
            let listed = workspace.terminals.iter();
            listed
                .filter(|entry| entry.in_drawer() == in_drawer)
                .map(|entry| {
                    let exit = entry.terminal.exit();
                    TerminalStatus {
                        id: entry.id,
                        title: entry.title(),
                        exited: exit.is_some(),
                        command: entry.command.clone(),
                        exit_code: exit.flatten(),
                        used_by_model: entry.used_by_model(),
                    }
                })
                .collect()
        });
        let mut scheduled_wakes: Vec<_> = meta.pending_wakes(session.runs()).cloned().collect();
        scheduled_wakes.sort_by_key(|wake| (wake.next_at.is_none(), wake.next_at));
        Some(SessionStatus {
            session_id: session_id.to_string(),
            title: meta.title.clone(),
            cwd: meta.cwd.clone(),
            attachments_dir: self.attachments_dir_for(session_id),
            provider: meta.provider,
            requested_model: meta.model.clone(),
            requested_profile_id: meta.profile_id.clone(),
            collaboration_id: meta.collaboration_id.clone(),
            acp_agent_id: meta.acp_agent_id.clone(),
            project_id: meta.project_id.clone(),
            background_tasks: self.background_rows(session),
            scheduled_wakes,
            native_subagents: native_subagents(session),
            workflow_runs: workflow_runs(&session.timeline),
            queued_messages: session
                .queue
                .iter()
                .filter(|message| !message.kind.hands_over())
                .map(|message| QueuedMessageStatus {
                    delivery_key: message.delivery_key.clone(),
                    id: message.id,
                    editable: Self::queued_message_editable(session, message.id),
                    text: message.text.clone(),
                    fire_at_unix_secs: message.not_before.and_then(|time| {
                        time.duration_since(UNIX_EPOCH)
                            .ok()
                            .map(|duration| duration.as_secs())
                    }),
                    space_held: self.queued_held(session, message),
                    origin: Some(message.origin),
                    sender: message.envelope.sender.clone(),
                    message_id: message.envelope.message_id.clone(),
                    pending: session.pending_of(message),
                    attachments: attachment_paths(&message.attachments),
                })
                .collect(),
            review_comment_drafts: self
                .review_comment_drafts
                .get(session_id)
                .cloned()
                .unwrap_or_default(),
            terminals,
            command_terminals,
            active_terminal_id: workspace.active_id,
            terminal_splits: workspace.splits.clone(),
            terminal_contexts: workspace.contexts.clone(),
            terminal_open: workspace.open,
            terminal_height: workspace.height.clamp(120., 600.),
            delivery_in_flight: session.delivery_in_flight,
            activity: activity.session_activity(meta, Some(session)),
            preparing_turn: session.preparing_turn(),
            goal_control: meta.provider.caps().goals,
            manual_compaction: meta.provider.caps().manual_compaction,
            side_questions: session.can_ask_side_question(),
            background_control: session.background_control(),
            harness_option_labels: matches!(
                meta.provider.caps().option_descriptors,
                OptionDescriptors::Wire
            ),
            stopping: session.interrupt_requested,
            stopping_since: session
                .interrupt_requested_at
                .filter(|_| session.interrupt_requested),
            turn_retry: matches!(session.runtime, Runtime::Live(_))
                .then(|| session.timeline.turn_retry.clone())
                .flatten(),
            goal: session.timeline.goal.clone(),
            prompt_suggestion: session
                .prompt_suggestion
                .clone()
                .filter(|_| self.settings.prompt_suggestions),
            rewind: self.rewind_status(session),
            fork_at: self.fork_status(session),
            queue_held: session.queue_held && !session.queue.is_empty(),
            checkout_blocked: Self::checkout_blocked(session),
            conversation_read_only: Self::conversation_read_only(meta),
            terminal_limit_reached: self.terminal_limit_reached(session_id),
            terminal_split_available: self.terminal_split_available(session_id),
            usage: session.timeline.usage,
            context_window,
            running_turn: session
                .turn_in_flight
                .then(|| session.timeline.running_turn())
                .flatten(),
            pending_approvals: approvals.to_vec(),
            pending_user_input: user_input.cloned(),
            child_requests: self.child_requests(session_id),
            steering_supported: session.can_steer(),
            provider_option_descriptors,
            provider_option_selections,
            provider_option_unconfirmed,
            provider_option_requested_selections: meta.option_selections.clone(),
            running_model,
            model_unconfirmed,
            provider_commands: session.provider_commands.clone(),
            git_branch: session.git_branch.clone(),
            branches: session.branches.clone(),
            draft: session.draft,
            draft_workspace: session.draft_workspace.clone(),
            worktree: meta.worktree.clone(),
            preparing_worktree: session.preparing_worktree,
            relay_confirmation,
            model_pending_restart: session.model_changed_while_live(),
            options_pending_restart: session.options_changed_while_live(),
            injected_tools: self.injected_tools(session),
            control: self.control_status(meta),
            dual: session.dual_status(),
        })
    }

    fn subscribed_session_status_snapshots(&self) -> HashMap<String, SessionStatus> {
        let mut activity = None;
        self.subscriptions
            .iter()
            .filter_map(|topic| {
                let Topic::SessionStatus { session_id } = topic else {
                    return None;
                };
                let activity = activity.get_or_insert_with(|| ActivityProjection::new(self));
                Some((
                    session_id.clone(),
                    self.session_status_with_activity(session_id, activity)?,
                ))
            })
            .collect()
    }

    pub(super) fn upsert_session_in_memory(&mut self, meta: SessionMeta) {
        let existing = self.sessions.iter().find(|existing| existing.id == meta.id);
        let archived_metadata_changed = existing != Some(&meta)
            && (meta.archived_at.is_some()
                || existing.is_some_and(|old| old.archived_at.is_some()));
        let sharing_may_change = existing
            .is_none_or(|old| old.cwd != meta.cwd || old.worktree != meta.worktree)
            && (self.archived_sharing_affected(&meta)
                || existing.is_some_and(|old| self.archived_sharing_affected(old)));
        if archived_metadata_changed || sharing_may_change {
            self.archived_revision += 1;
        }
        match self
            .sessions
            .iter_mut()
            .find(|existing| existing.id == meta.id)
        {
            Some(existing) => *existing = meta,
            None => self.sessions.push(meta),
        }
        self.sessions
            .sort_by_key(|meta| std::cmp::Reverse(meta.updated_at));
    }

    pub fn store_write_barrier(
        &mut self,
        cx: &mut HostCx,
    ) -> smol::channel::Receiver<Result<(), String>> {
        let (completion, barrier) = smol::channel::bounded(1);
        self.enqueue_store_write(StoreWrite::Flush(completion), cx);
        barrier
    }
}

const MAX_NATIVE_SUBAGENT_PREVIEW_CHARS: usize = 240;

fn compact_preview(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = 0usize;
    for word in text.split_whitespace() {
        if chars > 0 {
            if chars >= MAX_NATIVE_SUBAGENT_PREVIEW_CHARS {
                out.push('…');
                break;
            }
            out.push(' ');
            chars += 1;
        }
        for ch in word.chars() {
            if chars >= MAX_NATIVE_SUBAGENT_PREVIEW_CHARS {
                out.push('…');
                return Some(out);
            }
            out.push(ch);
            chars += 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn native_subagents(session: &ActiveSession) -> Vec<NativeSubagentStatus> {
    session
        .timeline
        .subagents()
        .filter_map(|subagent| {
            let ItemContent::Subagent {
                agent_type,
                description,
                status,
                summary,
                model,
                effort,
                in_run,
            } = subagent.content
            else {
                return None;
            };
            Some(NativeSubagentStatus {
                item_id: subagent.id.to_owned(),
                agent_type: agent_type.clone(),
                description: description.clone(),
                status: *status,
                background: subagent.background,
                preview: summary
                    .as_deref()
                    .filter(|_| subagent.run.is_none())
                    .and_then(compact_preview),
                model: model.clone(),
                effort: effort.clone(),
                started_at: subagent.ts,
                ended_at: subagent
                    .finished_ts
                    .filter(|_| *status != ItemStatus::InProgress),
                run: subagent.run.map(str::to_owned),
                place: in_run.clone(),
                progress: session.subagent_progress.get(subagent.id).cloned(),
            })
        })
        .collect()
}

fn workflow_runs(timeline: &Timeline) -> Vec<WorkflowRunStatus> {
    timeline
        .entries
        .iter()
        .filter_map(|entry| {
            let EntryContent::Item(ItemContent::ToolCall {
                status,
                workflow: Some(workflow),
                ..
            }) = &entry.content
            else {
                return None;
            };
            Some(WorkflowRunStatus {
                item_id: entry.id.clone(),
                status: *status,
                started_at: entry.ts,
                ended_at: entry.finished_ts,
                workflow: (**workflow).clone(),
            })
        })
        .collect()
}

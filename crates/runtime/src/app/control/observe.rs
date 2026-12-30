use super::start_options::{ModelOptions, StartOptions};
use super::*;
use crate::app::snapshots::ActivityProjection;
use control_mcp::{
    GetGitParams, GetPullRequestParams, GetSettingsParams, GetThreadParams, GitWhat, ItemKind,
    ListProjectsParams, ListProvidersParams, ListThreadsParams, ReviewCandidatesParams,
    SearchParams, ThreadState, settlement_reason as reason,
};
use std::collections::BTreeMap;
use tcode_core::control::{
    AgentAccess, AgentGrant, FollowUp, ModelGrant, SettlementAutomation, StartedBy,
};
use tcode_core::pull_request::{
    PullRequestKey, PullRequestState, PullRequestSyncError, ThreadPullRequestLink,
};
use tcode_core::settings::provider_key;
use tcode_core::usage::ProviderUsage;
use tcode_services::session_search::{SearchFilter, SearchKind, ThreadHits};
use tcode_services::thread_index::{IndexedLog, fence, redact};

const CHILDREN_LISTED: usize = 3;
const PAGE_LIMIT: u32 = 50;
const PAGE_CAP: u32 = 100;
const SEARCH_LIMIT: u32 = 20;
const SEARCH_CAP: u32 = 50;
const SEARCH_NOTE_ROOM: usize = 512;
const REVIEW_LIST_CAP: usize = 100;
const JUST_ACTIVE_MS: u64 = 10 * 60 * 1000;
const REVIEW_WINDOW_MS: u64 = 7 * DAY_MS;
const DAY_MS: u64 = 86_400_000;
const LAST_MESSAGE_BYTES: usize = 1500;
const SETTING_INLINE_BYTES: usize = 4096;
const VISIT_TIMES: &str = "last_visited";

control_dtos! {
    struct PullRequestRow @debug @clone { key: String, url: String, ?state: PullRequestState }
    struct WorktreeFacts @debug @clone { cwd: PathBuf, kind: &'static str, ?branch: String, ?base: String, ?dirty: bool, ?git_error: String }
    struct ThreadRow @debug @clone {
        id: String, title: String, ?project_id: String, provider: &'static str,
        ?profile_id: String, ?acp_agent_id: String, ?model: String, state: ThreadState,
        ?status: &'static str, ?settled_at: u64, ?archived_at: u64, !pinned: bool,
        ?follow_up: FollowUp, !parked: bool, ?last_activity_at: u64, ?last_human_message_at: u64,
        ?parent_session_id: String, *pull_requests: PullRequestRow,
        ?started_by: StartedBy, ?worktree: WorktreeFacts,
    }
    struct ThreadPage @debug { ?project_id: String, threads: Vec<ThreadRow>, total: usize, ?next_cursor: String }
    struct SettlementRuleFacts @debug @clone {
        ?after_days: f64, after_days_source: &'static str,
        on_merge: bool, on_merge_source: &'static str,
    }
    pub(super) struct SettlementExplanation @debug @clone {
        would_auto_settle: bool, ?due_at: u64, reasons: Vec<&'static str>,
        *running_on_machines: String, ?rule: SettlementRuleFacts,
    }
    struct QueueCounts @debug @default { human: usize, agent: usize, server: usize, scheduled: usize }
    struct PendingApproval @debug { id: String, kind: &'static str, options: Vec<ApprovalChoice> }
    struct ApprovalChoice @debug { id: String, label: String, kind: agent::ApprovalOptionKind }
    struct PendingInput @debug { request_id: String, questions: usize }
    struct Lineage @debug {
        *children: String, ?children_total: usize, pending_fork: bool,
        ?forked_from: String, ?imported_from: String, native_subagent: bool, ?workflow_run: String,
        ?remote_parent: tcode_core::control::RemoteParent, *remote_children: tcode_core::control::RemoteChild,
    }
    struct TerminalRow @debug { id: u64, label: String }
    struct ThreadDetail @debug {
        #[serde(flatten)] thread: ThreadRow, settlement: SettlementExplanation,
        activity: SessionActivity, queue: QueueCounts, *pending_approvals: PendingApproval,
        ?pending_input: PendingInput, ?control: tcode_protocol::ControlStatus,
        lineage: Lineage, ?last_reply: String, ?omitted: String, ?report: tcode_core::settlement::AgentReport,
        *watches: tcode_core::control::ControlWatch, *terminals: TerminalRow,
    }
    struct SearchHitRow @debug { anchor: String, turn: usize, kind: SearchKind, ?ts: u64, snippet: String }
    struct ThreadCount @debug {
        thread_id: String, title: String, hits: usize,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")] turns: BTreeMap<usize, usize>,
    }
    struct ThreadTitle @debug { thread_id: String, title: String }
    struct SearchAnswer @debug {
        hits: Vec<SearchHitRow>, *titles: ThreadTitle, *threads: ThreadCount, total: usize,
        ?next_cursor: String, %redacted: usize, *omitted: String,
    }
    struct DiffFile @debug { path: String, kind: agent::FileChangeKind }
    struct GitAnswer @debug @default {
        ?thread_id: String, ?project_id: String, cwd: PathBuf, ?status: GitStatus,
        ?files: Vec<DiffFile>, ?diff: String, ?branches: Vec<String>, ?current_branch: String,
        ?error: String, %redacted: usize, *omitted: String,
    }
    struct PullRequestAnswer<'a> @debug { key: String, pull_request: &'a ThreadPullRequestLink }
    struct GoalFacts @debug { pause: bool, live: bool }
    struct RewindFacts @debug {
        modes: &'static [agent::RewindMode], first_turn_conversation: bool,
        steer_targets: bool, later_history: agent::LaterHistory,
    }
    struct CapsFacts @debug {
        steering: bool, fork: bool, fork_at: bool, ?native_rewind: RewindFacts,
        manual_compaction: bool, ?goals: GoalFacts, per_turn_effort: bool,
        mcp_servers: bool, native_computer_use: bool,
    }
    struct ProfileStatus @debug {
        installed: bool, ?version: String, ?status: tcode_core::provider_status::ProviderStatusKind,
        ?auth: tcode_core::provider_status::ProviderAuth,
        ?diagnostic: tcode_core::provider_status::ProviderProbeDiagnostic, ?message: String,
        !checking: bool, ?login: tcode_core::provider_status::ProviderLogin, ?supported_from: String,
    }
    struct UsageRow @debug {
        id: String, display_name: String, ?email: String, ?usage: tcode_core::usage::ProviderUsage,
    }
    struct ProviderUsageRow @debug { kind: &'static str, profiles: Vec<UsageRow> }
    struct ProfileRow @debug {
        id: String, display_name: String, ?status: ProfileStatus,
        ?usage: tcode_core::usage::ProviderUsage, *env_names: String,
        *custom_models: String, *hidden_models: String, ?startable_models: Vec<String>,
    }
    struct VersionFacts @debug {
        ?installed: String, ?latest: String, update_available: bool, ?latest_error: String,
        checking: bool, updating: bool, ?update_command: String, update_requires_terminal: bool,
    }
    struct AcpAgentRow @debug {
        id: String, name: String, version: String,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")] options: StartOptions,
    }
    struct ProviderRow @debug {
        kind: &'static str, caps: CapsFacts, ?version: VersionFacts,
        *models: String, ?default_model: String,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")] model_names: BTreeMap<String, String>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")] options: StartOptions,
        *model_options: ModelOptions,
        models_loading: bool, ?models_error: String,
        *profiles: ProfileRow, *acp_agents: AcpAgentRow,
    }
    struct ProvidersAnswer @debug { providers: Vec<ProviderRow>, *disabled: String }
    struct LastTurn @debug @clone {
        ?status: TurnStatus, ?assistant_message: String, #[serde(skip)] said: Option<String>,
    }
    struct ReviewCandidate @debug {
        #[serde(flatten)] thread: ThreadRow, settlement: SettlementExplanation,
        ?last_turn: LastTurn, pending_approval: bool, pending_input: bool,
        manual_unsettle: bool, ?idle_days: u64,
    }
    struct CollapsedRow @debug { id: String, title: String, reason: &'static str }
    struct Coverage @debug { projects: usize, threads: usize, subagents: usize, without_enough_data: usize, window_since: u64 }
    struct UnattributedWorktree @debug { project_id: String, root: PathBuf }
    struct ReviewAnswer @debug {
        ?project_id: String, candidates: Vec<ReviewCandidate>, *collapsed: CollapsedRow,
        *unattributed_dirty_worktrees: UnattributedWorktree, coverage: Coverage,
        %redacted: usize, *omitted: String,
    }
}

fn fit_search(
    answer: &mut SearchAnswer,
    offset: usize,
    threads: Vec<ThreadHits>,
    titles: &HashMap<String, String>,
) {
    let room = RESPONSE_CAP - SEARCH_NOTE_ROOM;
    let (rows, turns): (Vec<ThreadCount>, Vec<_>) = threads
        .into_iter()
        .map(|thread| {
            let row = ThreadCount {
                title: titles.get(&thread.thread_id).cloned().unwrap_or_default(),
                thread_id: thread.thread_id,
                hits: thread.hits,
                turns: BTreeMap::new(),
            };
            (row, thread.turns)
        })
        .unzip();
    let page_room = room - json_len(&rows).min(room / 4);
    let page = answer.hits.len();
    loop {
        answer.next_cursor = (answer.total > offset + answer.hits.len())
            .then(|| (offset + answer.hits.len()).to_string());
        if answer.hits.len() <= 1 || json_len(answer) <= page_room {
            break;
        }
        answer.hits.pop();
    }
    if answer.hits.len() < page {
        answer.omitted.push(format!(
            "{} of the page's {page} hits fit; next_cursor continues after them",
            answer.hits.len()
        ));
    }
    let mut used = json_len(answer);
    let all = rows.len();
    if answer.hits.len() == answer.total {
        for ThreadCount {
            thread_id, title, ..
        } in rows
        {
            let row = ThreadTitle { thread_id, title };
            used += json_len(&row) + 1;
            if used > room {
                answer.omitted.push(format!(
                    "titles lists {} of {all} threads",
                    answer.titles.len()
                ));
                break;
            }
            answer.titles.push(row);
        }
        return;
    }
    let shown: HashSet<&str> = answer
        .hits
        .iter()
        .filter_map(|hit| hit.anchor.rsplit_once('#'))
        .map(|(thread_id, _)| thread_id)
        .collect();
    let mut listed = vec![false; all];
    for of_shown_hits in [true, false] {
        for (row, listed) in rows.iter().zip(&mut listed) {
            if shown.contains(row.thread_id.as_str()) != of_shown_hits {
                continue;
            }
            let size = json_len(row) + 1;
            if used + size > room {
                break;
            }
            used += size;
            *listed = true;
        }
    }
    let (rows, turns): (Vec<ThreadCount>, Vec<_>) = rows
        .into_iter()
        .zip(turns)
        .zip(listed)
        .filter_map(|(row, listed)| listed.then_some(row))
        .unzip();
    answer.threads = rows;
    if answer.threads.len() < all {
        let counted: usize = answer.threads.iter().map(|thread| thread.hits).sum();
        answer.omitted.push(format!(
            "threads lists {} of {all} threads with hits ({} hits not counted there); \
             search with thread_ids to count the others",
            answer.threads.len(),
            answer.total - counted,
        ));
    }
    let mut listed = 0;
    for (row, turns) in answer.threads.iter_mut().zip(turns) {
        let turns: BTreeMap<usize, usize> = turns.into_iter().collect();
        let size = json_len(&turns) + r#","turns":"#.len();
        if used + size > room {
            break;
        }
        used += size;
        row.turns = turns;
        listed += 1;
    }
    if listed < answer.threads.len() {
        answer.omitted.push(format!(
            "turns are listed for the first {listed} threads; search with thread_ids for the others"
        ));
    }
}

pub(super) fn pull_request_label(key: &PullRequestKey) -> String {
    format!("{}/{}#{}", key.host, key.repository, key.number)
}

pub(super) fn find_pull_request<'a>(
    meta: &'a SessionMeta,
    key: &str,
) -> Option<&'a ThreadPullRequestLink> {
    let name = key.trim();
    meta.pull_requests
        .iter()
        .filter(|link| link.visible())
        .find(|link| {
            let key = &link.key;
            [
                pull_request_label(key),
                format!("{}#{}", key.repository, key.number),
            ]
            .iter()
            .chain([&link.url])
            .any(|known| known.eq_ignore_ascii_case(name))
        })
}

fn link_in_ms(link: &ThreadPullRequestLink) -> ThreadPullRequestLink {
    let mut link = link.clone();
    link.linked_at = link.linked_at.map(unix_ms);
    if let Some(snapshot) = &mut link.snapshot {
        snapshot.synced_at = unix_ms(snapshot.synced_at);
    }
    if let Some(PullRequestSyncError::RateLimited { retry_at }) = &mut link.sync_error {
        *retry_at = unix_ms(*retry_at);
    }
    link
}

fn usage_in_ms(usage: &ProviderUsage) -> ProviderUsage {
    let mut usage = usage.clone();
    usage.fetched_at = unix_ms(usage.fetched_at);
    for window in &mut usage.windows {
        window.resets_at = window.resets_at.map(unix_ms);
    }
    usage
}

fn last_reply(store: &SessionStore, thread_id: &str) -> std::io::Result<Option<u64>> {
    let starts = store
        .turn_index(thread_id)?
        .map_or_else(Vec::new, |index| index.starts);
    let mut turns = 1;
    loop {
        let from = starts
            .len()
            .checked_sub(turns)
            .and_then(|turn| starts.get(turn).copied())
            .unwrap_or(0);
        let log = IndexedLog::build(&store.read_rows(thread_id, from..u64::MAX)?);
        let reply = log
            .entries()
            .filter(|(_, entry)| {
                matches!(
                    entry.content,
                    EntryContent::Item(ItemContent::AssistantMessage { .. })
                )
            })
            .last()
            .map(|(position, _)| position);
        if reply.is_some() || from == 0 {
            return Ok(reply);
        }
        turns *= 2;
    }
}

fn thread_state(meta: &SessionMeta) -> ThreadState {
    if meta.archived_at.is_some() {
        ThreadState::Archived
    } else if meta.is_settled() {
        ThreadState::Settled
    } else {
        ThreadState::Active
    }
}

fn worktree_facts(meta: &SessionMeta) -> WorktreeFacts {
    WorktreeFacts {
        cwd: meta.cwd.clone(),
        kind: if meta.worktree.is_some() {
            "dedicated"
        } else {
            "checkout"
        },
        branch: meta.worktree.as_ref().map(|w| w.branch.clone()),
        base: meta.worktree.as_ref().map(|w| w.base.clone()),
        dirty: None,
        git_error: None,
    }
}

fn shared_project<'a>(rows: impl Iterator<Item = &'a mut ThreadRow>) -> Option<String> {
    let mut rows: Vec<&mut ThreadRow> = rows.collect();
    let shared = rows.first()?.project_id.clone()?;
    if rows.len() < 2
        || rows
            .iter()
            .any(|row| row.project_id.as_ref() != Some(&shared))
    {
        return None;
    }
    for row in &mut rows {
        row.project_id = None;
    }
    Some(shared)
}

fn dirty_state(cwd: &Path) -> Result<Option<bool>, String> {
    let status = tcode_services::git::read_status(cwd)?;
    Ok(status.is_repo.then_some(status.has_working_tree_changes))
}

impl WorktreeFacts {
    fn read_dirty(&mut self, states: &HashMap<PathBuf, Result<Option<bool>, String>>) {
        match states.get(&self.cwd) {
            Some(Ok(dirty)) => self.dirty = *dirty,
            Some(Err(error)) => self.git_error = Some(error.clone()),
            None => {}
        }
    }
}

fn dirty_states(
    cwds: impl IntoIterator<Item = PathBuf>,
) -> HashMap<PathBuf, Result<Option<bool>, String>> {
    let mut states = HashMap::new();
    for cwd in cwds {
        if let std::collections::hash_map::Entry::Vacant(entry) = states.entry(cwd) {
            let dirty = dirty_state(entry.key());
            entry.insert(dirty);
        }
    }
    states
}

fn parse_cursor(cursor: &str) -> Result<(u64, &str), String> {
    cursor
        .split_once(':')
        .and_then(|(at, id)| Some((at.parse().ok()?, id)))
        .ok_or_else(|| format!("invalid cursor: {cursor}"))
}

pub(in crate::app) fn tail(text: &str, max: usize) -> (&str, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    if let Some(line) = text[start..].find('\n') {
        start += line + 1;
    }
    (&text[start..], true)
}

fn approval_kind(kind: &agent::ApprovalKind) -> &'static str {
    match kind {
        agent::ApprovalKind::ExecCommand { .. } => "exec_command",
        agent::ApprovalKind::FileRead { .. } => "file_read",
        agent::ApprovalKind::FileChange { .. } => "file_change",
        agent::ApprovalKind::ToolUse { .. } => "tool_use",
        agent::ApprovalKind::Plan { .. } => "plan",
    }
}

fn last_turn(thread_id: &str, timeline: &Timeline) -> (LastTurn, usize) {
    let message = timeline
        .entries
        .iter()
        .rev()
        .find_map(|entry| match &entry.content {
            EntryContent::Item(ItemContent::AssistantMessage { text, .. }) => Some(text.as_str()),
            _ => None,
        });
    let (said, redacted) = match message {
        Some(text) => {
            let (text, redacted) = redact(text);
            (Some(text), redacted)
        }
        None => (None, 0),
    };
    (
        LastTurn {
            status: timeline.last_turn_status,
            assistant_message: said
                .as_ref()
                .map(|said| fence(&format!("last assistant message of {thread_id}"), said)),
            said,
        },
        redacted,
    )
}

fn stored_last_turn(
    store: &SessionStore,
    thread_id: &str,
) -> std::io::Result<Option<(LastTurn, usize)>> {
    let Some(start) = store
        .turn_index(thread_id)?
        .and_then(|index| index.starts.last().copied())
    else {
        return Ok(None);
    };
    let log = store.read_rows(thread_id, start..u64::MAX)?;
    let timeline = Timeline::fold_stored(&log.records);
    Ok(Some(last_turn(thread_id, &timeline)))
}

fn search_kinds(kinds: &[ItemKind], omitted: &mut Vec<String>) -> Vec<SearchKind> {
    let mut mapped = Vec::new();
    for kind in kinds {
        let kind = match kind {
            ItemKind::UserMessage => SearchKind::UserMessage,
            ItemKind::AssistantMessage => SearchKind::AssistantMessage,
            ItemKind::Command => SearchKind::CommandExecution,
            ItemKind::FileChange => SearchKind::FileChange,
            ItemKind::ToolCall => SearchKind::ToolCall,
            ItemKind::Steer => SearchKind::Steer,
            ItemKind::Subagent | ItemKind::ImageRead | ItemKind::WebSearch | ItemKind::Other => {
                SearchKind::Other
            }
            ItemKind::Reasoning => {
                omitted.push("reasoning is not indexed and was not searched".into());
                continue;
            }
        };
        if !mapped.contains(&kind) {
            mapped.push(kind);
        }
    }
    if mapped.contains(&SearchKind::Other) {
        omitted.push(
            "subagent, image_read, web_search and other items are indexed as one kind, so asking \
             for any of them matches all four"
                .into(),
        );
    }
    mapped
}

impl AppState {
    pub(super) fn op_list_projects(
        &mut self,
        caller: &Caller,
        _params: ListProjectsParams,
        _cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        let projects: Vec<serde_json::Value> = self
            .projects
            .iter()
            .filter(|project| caller.holds_project(&project.id))
            .map(|project| {
                let (mut active, mut settled, mut archived) = (0, 0, 0);
                for meta in self.sessions.iter().filter(|meta| {
                    meta.project_id.as_deref() == Some(project.id.as_str())
                        && self.open_to(caller, meta)
                }) {
                    match thread_state(meta) {
                        ThreadState::Archived => archived += 1,
                        ThreadState::Settled => settled += 1,
                        ThreadState::Active => active += 1,
                    }
                }
                let mut listed = serde_json::json!({
                    "id": project.id,
                    "root": project.root,
                    "quick_chat": project.quick_chat,
                    "threads": { "active": active, "settled": settled, "archived": archived },
                });
                if (project.root.file_name()).is_none_or(|folder| folder != project.name.as_str()) {
                    listed["name"] = project.name.as_str().into();
                }
                listed
            })
            .collect();
        Ok(serde_json::json!({ "projects": projects }))
    }

    fn activity_at(&self, meta: &SessionMeta) -> u64 {
        self.thread_activity
            .get(&meta.id)
            .and_then(|activity| activity.last_activity_at())
            .unwrap_or(meta.created_at.saturating_mul(1000))
    }

    fn thread_row(&self, meta: &SessionMeta) -> ThreadRow {
        let activity = self.thread_activity.get(&meta.id);
        ThreadRow {
            id: meta.id.clone(),
            title: meta.title.clone(),
            project_id: meta.project_id.clone(),
            provider: provider_key(meta.provider),
            profile_id: meta.profile_id.clone(),
            acp_agent_id: meta.acp_agent_id.clone(),
            model: meta.model.clone(),
            state: thread_state(meta),
            status: None,
            settled_at: meta.settled_at.map(unix_ms),
            archived_at: meta.archived_at.map(unix_ms),
            pinned: meta.pinned_at.is_some(),
            follow_up: meta.follow_up.clone().map(|mut follow_up| {
                follow_up.since = unix_ms(follow_up.since);
                follow_up
            }),
            parked: meta.parked_at.is_some(),
            last_activity_at: activity.and_then(|activity| activity.last_activity_at()),
            last_human_message_at: activity.and_then(|activity| activity.last_human_message_at),
            parent_session_id: meta.parent_session_id.clone(),
            pull_requests: meta
                .pull_requests
                .iter()
                .filter(|link| link.visible())
                .map(|link| PullRequestRow {
                    key: pull_request_label(&link.key),
                    url: link.url.clone(),
                    state: link.snapshot.as_ref().map(|snapshot| snapshot.state),
                })
                .collect(),
            started_by: meta.started_by.clone(),
            worktree: None,
        }
    }

    pub(super) fn settlement_explanation(
        &self,
        meta: &SessionMeta,
        now: u64,
        projection: &ActivityProjection<'_>,
    ) -> SettlementExplanation {
        let activity = self.thread_activity.get(&meta.id);
        let automation = self.settings.settlement_automation;
        let tcode_core::settlement::SettlementBlockers {
            pending_approval,
            pending_input,
            live_run,
            background_work,
            unsettled_children,
            pull_request_watches,
            pending_human_message,
            scheduled_wake,
            pending_agent_message,
        } = self.settlement_blockers(meta, projection);
        let mut reasons: Vec<&'static str> = [
            (meta.archived_at.is_some(), reason::ARCHIVED),
            (
                meta.archived_at.is_none() && meta.is_settled(),
                reason::SETTLED,
            ),
            (
                meta.settled_override == Some(SettledOverride::Active),
                reason::OVERRIDE_ACTIVE,
            ),
            (meta.auto_settle_disabled_at.is_some(), reason::KEEP),
            (meta.pinned_at.is_some(), reason::PINNED),
            (meta.parent_session_id.is_some(), reason::ORCHESTRATE_CHILD),
            (
                automation == SettlementAutomation::Off,
                reason::AUTOMATION_OFF,
            ),
            (
                automation == SettlementAutomation::Suggest,
                reason::AUTOMATION_SUGGEST_ONLY,
            ),
            (meta.follow_up.is_some(), reason::FOLLOW_UP),
            (meta.parked_at.is_some(), reason::PARKED),
            (pending_agent_message, reason::PENDING_AGENT_MESSAGE),
            (pending_approval, reason::PENDING_APPROVAL),
            (pending_input, reason::PENDING_INPUT),
            (live_run, reason::LIVE_RUN),
            (background_work, reason::BACKGROUND_WORK),
            (unsettled_children, reason::UNSETTLED_CHILDREN),
            (pull_request_watches, reason::PULL_REQUEST_WATCHES),
            (pending_human_message, reason::PENDING_HUMAN_MESSAGE),
            (scheduled_wake, reason::SCHEDULED_WAKE),
        ]
        .into_iter()
        .filter_map(|(holds, key)| holds.then_some(key))
        .collect();
        let rule = self.settlement_rule(meta);
        let due = self.settlement_due(meta, now, projection);
        if reasons.is_empty() && due.is_none() {
            reasons.push(if activity.is_none() {
                reason::ACTIVITY_UNKNOWN
            } else if rule.after_days_from_project {
                reason::PROJECT_TIME_RULE_OFF
            } else {
                reason::TIME_RULE_OFF
            });
        }
        let source = |from_project: bool| if from_project { "project" } else { "settings" };
        let would_auto_settle = reasons.is_empty();
        SettlementExplanation {
            would_auto_settle,
            due_at: due.filter(|_| would_auto_settle).map(|due| due.due_at),
            reasons,
            running_on_machines: crate::app::machines::running_remote_children(meta)
                .map(|child| format!("{}@{}", child.thread_id, child.machine))
                .collect(),
            rule: (rule.after_days_from_project || rule.on_merge_from_project).then(|| {
                SettlementRuleFacts {
                    after_days: rule.after_days,
                    after_days_source: source(rule.after_days_from_project),
                    on_merge: rule.on_merge,
                    on_merge_source: source(rule.on_merge_from_project),
                }
            }),
        }
    }

    pub(super) fn op_list_threads(
        &mut self,
        caller: &Caller,
        params: ListThreadsParams,
        cx: &mut HostCx,
    ) -> Answer {
        let scope = match caller.scope(params.scope.clone()) {
            Ok(scope) => scope,
            Err(refusal) => return Answer::Now(Err(refusal)),
        };
        let states = params
            .states
            .clone()
            .unwrap_or_else(|| vec![ThreadState::Active, ThreadState::Settled]);
        let title_query = params.title_query.as_deref().map(str::to_lowercase);
        let include_children = params.include_children.unwrap_or(false);
        let include_worktree = params.include_worktree.unwrap_or(false);
        let after = match params.cursor.as_deref().map(parse_cursor).transpose() {
            Ok(after) => after,
            Err(error) => return Answer::Now(Err(error)),
        };
        let limit = params.limit.unwrap_or(PAGE_LIMIT).clamp(1, PAGE_CAP) as usize;
        let mut matching: Vec<(u64, &SessionMeta)> = self
            .sessions
            .iter()
            .filter(|meta| {
                self.covered(caller, &scope, meta)
                    && states.contains(&thread_state(meta))
                    && (include_children || meta.parent_session_id.is_none())
                    && params
                        .follow_up
                        .is_none_or(|wanted| meta.follow_up.is_some() == wanted)
                    && title_query
                        .as_deref()
                        .is_none_or(|query| meta.title.to_lowercase().contains(query))
            })
            .map(|meta| (self.activity_at(meta), meta))
            .filter(|(at, _)| {
                params.active_since.is_none_or(|since| *at >= since)
                    && params.active_before.is_none_or(|before| *at < before)
            })
            .collect();
        matching.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
        let start = after.map_or(0, |(cursor_at, cursor_id)| {
            matching.partition_point(|(at, meta)| {
                *at > cursor_at || (*at == cursor_at && meta.id.as_str() <= cursor_id)
            })
        });
        let page = &matching[start..];
        let shown = &page[..page.len().min(limit)];
        let next_cursor = (page.len() > shown.len())
            .then(|| shown.last().map(|(at, meta)| format!("{at}:{}", meta.id)))
            .flatten();
        let projection = ActivityProjection::new(self);
        let mut threads: Vec<ThreadRow> = shown
            .iter()
            .map(|(_, meta)| {
                let mut row = self.thread_row(meta);
                let activity = projection.session_activity(meta, self.resident(&meta.id));
                row.status = if activity.waiting_for_approval {
                    Some("waiting_for_approval")
                } else if activity.waiting_for_input {
                    Some("waiting_for_input")
                } else if activity.working || activity.turn_running {
                    Some("running")
                } else {
                    None
                };
                if include_worktree {
                    row.worktree = Some(worktree_facts(meta));
                }
                row
            })
            .collect();
        let total = matching.len();
        let project_id = shared_project(threads.iter_mut());
        if !include_worktree {
            return Answer::Now(to_json(&ThreadPage {
                project_id,
                threads,
                total,
                next_cursor,
            }));
        }
        Answer::Later(cx.unblock(move || {
            let dirty = dirty_states(
                threads
                    .iter()
                    .filter_map(|row| row.worktree.as_ref().map(|w| w.cwd.clone())),
            );
            for worktree in threads.iter_mut().filter_map(|row| row.worktree.as_mut()) {
                worktree.read_dirty(&dirty);
            }
            to_json(&ThreadPage {
                project_id,
                threads,
                total,
                next_cursor,
            })
        }))
    }

    pub(super) fn op_get_thread(
        &mut self,
        caller: &Caller,
        params: GetThreadParams,
        cx: &mut HostCx,
    ) -> Answer {
        let Some(meta) = self.find_meta(&params.thread_id) else {
            return Answer::Now(Err(format!("unknown thread: {}", params.thread_id)));
        };
        let written = self.store_write_barrier(cx);
        let projection = ActivityProjection::new(self);
        let resident = self.resident(&meta.id);
        let mut queue = QueueCounts::default();
        for message in resident.iter().flat_map(|session| &session.queue) {
            match message.origin {
                MessageOrigin::Human => queue.human += 1,
                MessageOrigin::Agent => queue.agent += 1,
                MessageOrigin::Server => queue.server += 1,
            }
            if message.not_before.is_some() {
                queue.scheduled += 1;
            }
        }
        let terminals = self
            .terminals_of(&meta.id)
            .into_iter()
            .flat_map(|workspace| &workspace.terminals)
            .map(|entry| TerminalRow {
                id: entry.id,
                label: entry.title(),
            })
            .collect();
        let mut thread = self.thread_row(&meta);
        thread.worktree = Some(worktree_facts(&meta));
        let mut activity = projection.session_activity(&meta, resident);
        activity.wakes.scheduled_at = activity.wakes.scheduled_at.map(unix_ms);
        activity.wakes.harness_at = activity.wakes.harness_at.map(unix_ms);
        let mut children: Vec<String> = self
            .child_session_ids(&meta.id)
            .into_iter()
            .filter(|child| self.reaches_thread(caller, child))
            .collect();
        let children_total = (children.len() > CHILDREN_LISTED).then_some(children.len());
        children.truncate(CHILDREN_LISTED);
        let mut detail = ThreadDetail {
            settlement: self.settlement_explanation(&meta, cx.clock().unix_millis(), &projection),
            activity,
            queue,
            pending_approvals: resident
                .into_iter()
                .flat_map(|session| &session.timeline.pending_approvals)
                .map(|approval| PendingApproval {
                    id: approval.id.clone(),
                    kind: approval_kind(&approval.kind),
                    options: approval
                        .options
                        .iter()
                        .map(|option| ApprovalChoice {
                            id: option.id.clone(),
                            label: option.label.clone(),
                            kind: option.kind,
                        })
                        .collect(),
                })
                .collect(),
            pending_input: resident
                .and_then(|session| session.timeline.pending_user_input.as_ref())
                .map(|input| PendingInput {
                    request_id: input.request_id.clone(),
                    questions: input.questions.len(),
                }),
            control: self.control_status(&meta).map(|mut control| {
                if let Some(grant) = &mut control.self_settle {
                    grant.granted_at = unix_ms(grant.granted_at);
                }
                control
            }),
            lineage: Lineage {
                children,
                children_total,
                pending_fork: meta.pending_fork.is_some(),
                forked_from: meta
                    .fork_origin
                    .as_ref()
                    .map(|origin| origin.thread_id.clone()),
                imported_from: meta.imported_from.clone(),
                native_subagent: meta.native_subagent.is_some(),
                workflow_run: meta.workflow_run.clone(),
                remote_parent: meta.remote_parent.clone(),
                remote_children: meta
                    .remote_children
                    .iter()
                    .filter(|child| self.reaches_threads_on(caller, &child.machine))
                    .cloned()
                    .map(|mut child| {
                        child.updated_at = unix_ms(child.updated_at);
                        child.reach = None;
                        child
                    })
                    .collect(),
            },
            last_reply: None,
            omitted: None,
            report: meta.has_lead().then(|| meta.report()),
            watches: meta
                .control_watches
                .iter()
                .filter(|watch| match &watch.machine {
                    Some(machine) => self.reaches_threads_on(caller, machine),
                    None => watch
                        .thread_ids
                        .iter()
                        .all(|thread| self.reaches_thread(caller, thread)),
                })
                .cloned()
                .map(|mut watch| {
                    watch.reach = None;
                    watch
                })
                .collect(),
            terminals,
            thread,
        };
        let store = self.store.clone();
        let host_cx = cx.clone();
        Answer::Later(cx.spawn_background(async move {
            let id = detail.thread.id.clone();
            let found =
                match crate::host::await_barrier(written, "the session store writer has stopped")
                    .await
                {
                    Ok(()) => {
                        host_cx
                            .unblock(move || {
                                last_reply(&store, &id).map_err(|error| error.to_string())
                            })
                            .await
                    }
                    Err(error) => Err(error),
                };
            match found {
                Ok(position) => {
                    detail.last_reply =
                        position.map(|position| format!("{}#{position}", detail.thread.id));
                }
                Err(error) => {
                    detail.omitted = Some(format!("last_reply could not be read: {error}"));
                }
            }
            to_json(&detail)
        }))
    }

    pub(super) fn op_search(
        &mut self,
        caller: &Caller,
        params: SearchParams,
        cx: &mut HostCx,
    ) -> Answer {
        let query = params.query.trim().to_owned();
        if query.is_empty() {
            return Answer::Now(Err("search needs a non-empty query".into()));
        }
        let scope = match caller.scope(params.scope.clone()) {
            Ok(scope) => scope,
            Err(refusal) => return Answer::Now(Err(refusal)),
        };
        let mut omitted = Vec::new();
        let searched = |meta: &SessionMeta| match &params.thread_ids {
            Some(ids) => ids.contains(&meta.id) && self.open_to(caller, meta),
            None => {
                self.covered(caller, &scope, meta)
                    || (meta.parent_session_id.as_deref() == Some(caller.thread_id.as_str())
                        && self.open_to(caller, meta))
            }
        };
        let mut readable: Vec<(u64, SessionMeta)> = self
            .sessions
            .iter()
            .filter(|meta| searched(meta))
            .map(|meta| (self.activity_at(meta), meta.clone()))
            .collect();
        for id in params.thread_ids.iter().flatten() {
            if !readable.iter().any(|(_, meta)| &meta.id == id) {
                omitted.push(format!("thread {id} is unknown or closed to this thread"));
            }
        }
        readable.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
        let sessions: Vec<SessionMeta> = readable.into_iter().map(|(_, meta)| meta).collect();
        let kinds = params
            .kinds
            .as_deref()
            .map(|kinds| search_kinds(kinds, &mut omitted));
        let offset: usize = match params.cursor.as_deref() {
            Some(cursor) => match cursor.parse() {
                Ok(offset) => offset,
                Err(_) => return Answer::Now(Err(format!("invalid cursor: {cursor}"))),
            },
            None => 0,
        };
        let asked = params.limit.unwrap_or(SEARCH_LIMIT);
        let filter = SearchFilter {
            kinds,
            limit: asked.clamp(1, SEARCH_CAP) as usize,
            offset,
        };
        if filter.kinds.as_ref().is_some_and(Vec::is_empty) {
            return Answer::Now(to_json(&SearchAnswer {
                hits: Vec::new(),
                titles: Vec::new(),
                threads: Vec::new(),
                total: 0,
                next_cursor: None,
                redacted: 0,
                omitted,
            }));
        }
        let search = self.session_search.clone();
        let titles: HashMap<String, String> = sessions
            .iter()
            .map(|meta| (meta.id.clone(), meta.title.clone()))
            .collect();
        Answer::Later(cx.unblock(move || {
            let results = search.search_filtered(&sessions, &query, &filter);
            omitted.extend(
                results
                    .unreadable
                    .iter()
                    .map(|thread| format!("a thread that could not be searched: {thread}")),
            );
            if asked > SEARCH_CAP && results.total > filter.offset + filter.limit {
                omitted.push(format!(
                    "limit {asked} lowered to {SEARCH_CAP}, the most per page"
                ));
            }
            let mut redactions = Vec::new();
            let hits: Vec<SearchHitRow> = results
                .hits
                .into_iter()
                .map(|hit| {
                    let (snippet, count) = redact(&hit.hit.snippet);
                    redactions.push(count);
                    SearchHitRow {
                        snippet,
                        anchor: format!("{}#{}", hit.hit.session_id, hit.position),
                        turn: hit.hit.turn,
                        kind: hit.kind,
                        ts: hit.ts,
                    }
                })
                .collect();
            let mut answer = SearchAnswer {
                hits,
                titles: Vec::new(),
                threads: Vec::new(),
                total: results.total,
                next_cursor: None,
                redacted: 0,
                omitted,
            };
            fit_search(&mut answer, filter.offset, results.threads, &titles);
            answer.redacted = redactions.iter().take(answer.hits.len()).sum();
            to_json(&answer)
        }))
    }

    pub(super) fn op_get_git(
        &mut self,
        caller: &Caller,
        params: GetGitParams,
        cx: &mut HostCx,
    ) -> Answer {
        let mut answer = GitAnswer::default();
        let cwd = match (&params.thread_id, &params.project_id) {
            (Some(thread_id), None) => {
                answer.thread_id = Some(thread_id.clone());
                self.find_meta(thread_id)
                    .map(|meta| meta.cwd)
                    .ok_or_else(|| format!("unknown thread: {thread_id}"))
            }
            (None, Some(project_id)) => {
                answer.project_id = Some(project_id.clone());
                if caller.holds_project(project_id) {
                    self.projects
                        .iter()
                        .find(|project| &project.id == project_id)
                        .map(|project| project.root.clone())
                        .ok_or_else(|| format!("unknown project: {project_id}"))
                } else {
                    Err(format!(
                        "refused: project {project_id} is outside the space this turn runs in"
                    ))
                }
            }
            _ => Err("pass exactly one of thread_id and project_id".into()),
        };
        answer.cwd = match cwd {
            Ok(cwd) => cwd,
            Err(error) => return Answer::Now(Err(error)),
        };
        Answer::Later(cx.unblock(move || {
            let cwd = answer.cwd.clone();
            match params.what {
                GitWhat::Status => match tcode_services::git::read_status(&cwd) {
                    Ok(status) if status.is_repo => answer.status = Some(status),
                    Ok(_) => answer.error = Some("not a git repository".into()),
                    Err(error) => answer.error = Some(error),
                },
                GitWhat::Branches => match tcode_services::git::list_git_branches(&cwd) {
                    Ok(branches) => {
                        answer.branches = Some(branches);
                        answer.current_branch = tcode_services::git::read_git_branch(&cwd);
                    }
                    Err(error) => answer.error = Some(error),
                },
                GitWhat::Diff => {
                    let diff = tcode_services::git::load_git_diff(
                        &cwd,
                        tcode_protocol::GitDiffScope::WorkingTree,
                        None,
                        false,
                    );
                    answer.error = diff.error;
                    if diff.truncated {
                        answer
                            .omitted
                            .push("git's diff was cut at the host's diff limit".into());
                    }
                    let mut text = String::new();
                    let mut left_out = 0;
                    for patch in diff
                        .changes
                        .iter()
                        .filter_map(|change| change.diff.as_ref())
                    {
                        if text.len() + patch.len() > RESPONSE_CAP {
                            left_out += 1;
                            continue;
                        }
                        text.push_str(patch);
                        if !patch.ends_with('\n') {
                            text.push('\n');
                        }
                    }
                    if left_out > 0 {
                        answer.omitted.push(format!(
                            "the diffs of {left_out} files did not fit the response budget"
                        ));
                    }
                    let (text, redacted) = redact(&text);
                    answer.redacted = redacted;
                    answer.diff = Some(text);
                    answer.files = Some(
                        diff.changes
                            .into_iter()
                            .map(|change| DiffFile {
                                path: change.path,
                                kind: change.kind,
                            })
                            .collect(),
                    );
                }
            }
            to_json(&answer)
        }))
    }

    pub(super) fn op_get_pull_request(
        &mut self,
        _caller: &Caller,
        params: GetPullRequestParams,
        _cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        let meta = self
            .find_meta(&params.thread_id)
            .ok_or_else(|| format!("unknown thread: {}", params.thread_id))?;
        let link = find_pull_request(&meta, &params.key).ok_or_else(|| {
            format!(
                "no pull request {} is linked to thread {}",
                params.key, params.thread_id
            )
        })?;
        to_json(&PullRequestAnswer {
            key: pull_request_label(&link.key),
            pull_request: &link_in_ms(link),
        })
    }

    pub(super) fn op_list_providers(
        &mut self,
        caller: &Caller,
        params: ListProvidersParams,
        _cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        let status = self.providers_status_snapshot();
        let control_agents = &self.settings.control.agents;
        let granted = |profile_id: &str| {
            caller
                .space
                .as_ref()
                .is_none_or(|space| space.policy.agent(profile_id).is_some())
                && control_agents.agent(profile_id).is_some()
        };
        let mut disabled = Vec::new();
        let mut providers = Vec::new();
        for kind in ProviderKind::NATIVE.into_iter().chain([ProviderKind::Acp]) {
            let mut profiles = Vec::new();
            let mut acp_agents = Vec::new();
            if kind == ProviderKind::Acp {
                let acp = Settings::builtin_profile_id(ProviderKind::Acp);
                for agent in self.settings.acp_agents.values().filter(|agent| {
                    agent.offered_for_new_sessions()
                        && control_agents
                            .agent(acp)
                            .is_some_and(|access| access.allows_acp_agent(Some(&agent.id)))
                        && caller.space.as_ref().is_none_or(|space| {
                            space
                                .policy
                                .agent(acp)
                                .is_some_and(|access| access.allows_acp_agent(Some(&agent.id)))
                        })
                }) {
                    if agent.enabled {
                        acp_agents.push(AcpAgentRow {
                            id: agent.id.clone(),
                            name: agent.name.clone(),
                            version: agent.version.clone(),
                            options: self.acp_start_options(&agent.id),
                        });
                    } else {
                        disabled.push(agent.name.clone());
                    }
                }
                if acp_agents.is_empty() {
                    continue;
                }
            } else {
                for profile in self.settings.profiles_for_kind(kind) {
                    if !granted(&profile.id) {
                        continue;
                    }
                    let name = self.settings.profile_display_name(&profile.id);
                    if !profile.settings.enabled {
                        disabled.push(name);
                        continue;
                    }
                    profiles.push(ProfileRow {
                        display_name: name,
                        status: status.provider_snapshots.get(&profile.id).cloned().map(
                            |snapshot| ProfileStatus {
                                installed: snapshot.installed,
                                version: snapshot.version,
                                status: snapshot.status,
                                auth: snapshot.auth,
                                diagnostic: snapshot.diagnostic,
                                message: snapshot.message,
                                checking: snapshot.checking,
                                login: snapshot.login,
                                supported_from: snapshot.supported_from,
                            },
                        ),
                        usage: status.provider_usage.get(&profile.id).map(usage_in_ms),
                        env_names: profile
                            .settings
                            .env
                            .iter()
                            .map(|var| var.name.clone())
                            .collect(),
                        custom_models: profile.settings.custom_models.clone(),
                        hidden_models: profile.settings.hidden_models.clone(),
                        startable_models: match control_agents.agent(&profile.id) {
                            Some(AgentAccess::Granted(AgentGrant {
                                models: ModelGrant::Only(models),
                                ..
                            })) => Some(models.clone()),
                            _ => None,
                        },
                        id: profile.id,
                    });
                }
                if profiles.is_empty() {
                    continue;
                }
            }
            let caps = kind.caps();
            let version = status.provider_versions.get(&kind);
            let catalog = status.model_catalogs.get(&kind).into_iter().flatten();
            let (options, model_options) = self.options_by_model(kind);
            providers.push(ProviderRow {
                kind: provider_key(kind),
                caps: CapsFacts {
                    steering: caps.supports_steering,
                    fork: caps.supports_fork,
                    fork_at: caps.fork_at,
                    native_rewind: caps.rewind.map(|rewind| RewindFacts {
                        modes: rewind.modes,
                        first_turn_conversation: rewind.first_turn_conversation,
                        steer_targets: rewind.steer_targets,
                        later_history: rewind.later_history,
                    }),
                    manual_compaction: caps.manual_compaction,
                    goals: caps.goals.map(|goals| GoalFacts {
                        pause: goals.pause,
                        live: goals.live,
                    }),
                    per_turn_effort: caps.per_turn_effort,
                    mcp_servers: caps.mcp_servers,
                    native_computer_use: caps.native_computer_use,
                },
                version: version.map(|version| VersionFacts {
                    installed: version.installed.clone(),
                    latest: version.latest.clone(),
                    update_available: version.update_available,
                    latest_error: version.latest_error.clone(),
                    checking: version.checking,
                    updating: version.updating,
                    update_command: version.update_command_summary.clone(),
                    update_requires_terminal: version.update_requires_terminal,
                }),
                models: catalog.clone().map(|model| model.id.clone()).collect(),
                default_model: catalog
                    .clone()
                    .find(|model| model.is_default)
                    .map(|model| model.id.clone()),
                model_names: catalog
                    .filter(|model| !respells(&model.display_name, &model.id))
                    .map(|model| (model.id.clone(), model.display_name.clone()))
                    .collect(),
                options,
                model_options,
                models_loading: status.models_loading.get(&kind).copied().unwrap_or(false),
                models_error: status.model_errors.get(&kind).cloned(),
                profiles,
                acp_agents,
            });
        }
        if params.usage_only == Some(true) {
            let rows: Vec<ProviderUsageRow> = providers
                .into_iter()
                .filter(|provider| !provider.profiles.is_empty())
                .map(|provider| ProviderUsageRow {
                    kind: provider.kind,
                    profiles: provider
                        .profiles
                        .into_iter()
                        .map(|profile| UsageRow {
                            id: profile.id,
                            display_name: profile.display_name,
                            email: profile
                                .status
                                .and_then(|status| status.auth)
                                .and_then(|auth| auth.email),
                            usage: profile.usage,
                        })
                        .collect(),
                })
                .collect();
            return Ok(serde_json::json!({ "providers": rows }));
        }
        to_json(&ProvidersAnswer {
            providers,
            disabled,
        })
    }

    pub(super) fn op_get_settings(
        &mut self,
        _caller: &Caller,
        params: GetSettingsParams,
        _cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        let mut settings = self.settings.clone();
        let unknown = settings.unknown.len();
        settings.unknown.clear();
        let mut settings = to_json(&settings)?;
        settings["tcode_plugins"] = self
            .tcode_plugin_states()
            .into_iter()
            .map(|plugin| (plugin.id, serde_json::Value::Bool(plugin.on)))
            .collect::<serde_json::Map<_, _>>()
            .into();
        strip_env_values(&mut settings);
        let mut omitted = Vec::new();
        if unknown > 0 {
            omitted.push(format!("{unknown} settings keys this build does not know"));
        }
        if let serde_json::Value::Object(fields) = &mut settings {
            match &params.keys {
                Some(keys) => {
                    let missing: Vec<&str> = keys
                        .iter()
                        .map(String::as_str)
                        .filter(|key| !fields.contains_key(*key))
                        .collect();
                    if !missing.is_empty() {
                        return Err(format!(
                            "unknown settings keys: {}; the keys are: {}",
                            missing.join(", "),
                            fields
                                .keys()
                                .map(String::as_str)
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                    fields.retain(|key, _| keys.iter().any(|wanted| wanted == key));
                }
                None => {
                    fields.remove(VISIT_TIMES);
                    if json_len(fields) > RESPONSE_CAP {
                        fields.retain(|key, value| {
                            let size = json_len(value);
                            if size > SETTING_INLINE_BYTES {
                                omitted.push(format!("{key} ({size} bytes): ask for it by keys"));
                            }
                            size <= SETTING_INLINE_BYTES
                        });
                    }
                }
            }
        }
        let redacted = redact_strings(&mut settings);
        let mut answer = serde_json::json!({ "settings": settings });
        if redacted > 0 {
            answer["redacted"] = redacted.into();
        }
        if !omitted.is_empty() {
            answer["omitted"] = omitted.into();
        }
        Ok(answer)
    }

    pub(super) fn op_review_candidates(
        &mut self,
        caller: &Caller,
        params: ReviewCandidatesParams,
        cx: &mut HostCx,
    ) -> Answer {
        let scope = match caller.scope(params.scope.clone()) {
            Ok(scope) => scope,
            Err(refusal) => return Answer::Now(Err(refusal)),
        };
        let now = cx.clock().unix_millis();
        let since = params
            .since
            .unwrap_or_else(|| now.saturating_sub(REVIEW_WINDOW_MS));
        let projection = ActivityProjection::new(self);
        let mut in_scope: Vec<(u64, &SessionMeta)> = self
            .sessions
            .iter()
            .filter(|meta| meta.archived_at.is_none() && self.covered(caller, &scope, meta))
            .map(|meta| (self.activity_at(meta), meta))
            .collect();
        in_scope.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
        let projects: Vec<(String, PathBuf)> = self
            .projects
            .iter()
            .filter(|project| !project.quick_chat && caller.covers_project(&scope, &project.id))
            .map(|project| (project.id.clone(), project.root.clone()))
            .collect();
        let thread_cwds: HashSet<PathBuf> =
            in_scope.iter().map(|(_, meta)| meta.cwd.clone()).collect();
        let threads = in_scope.len();
        let mut collapsed = Vec::new();
        let mut subagents = 0;
        let mut candidates = Vec::new();
        let mut cold = HashSet::new();
        let mut redacted = 0;
        let mut without_enough_data = 0;
        for (at, meta) in in_scope {
            let collapse = |reason| CollapsedRow {
                id: meta.id.clone(),
                title: meta.title.clone(),
                reason,
            };
            if meta.is_settled() && at < since {
                continue;
            }
            if meta.parent_session_id.is_some() {
                subagents += 1;
                continue;
            }
            let holds = self.settlement_blockers(meta, &projection);
            if holds.live_run {
                collapsed.push(collapse("running"));
                continue;
            }
            if now.saturating_sub(at) < JUST_ACTIVE_MS {
                collapsed.push(collapse("just_active"));
                continue;
            }
            let activity_known = self
                .thread_activity
                .get(&meta.id)
                .is_some_and(|activity| activity.last_activity_at().is_some());
            if !activity_known {
                without_enough_data += 1;
            }
            let last = match self.resident(&meta.id) {
                Some(session) => {
                    let (last, count) = last_turn(&meta.id, &session.timeline);
                    redacted += count;
                    Some(last)
                }
                None => {
                    cold.insert(meta.id.clone());
                    None
                }
            };
            let mut thread = self.thread_row(meta);
            thread.worktree = Some(worktree_facts(meta));
            candidates.push(ReviewCandidate {
                thread,
                settlement: self.settlement_explanation(meta, now, &projection),
                last_turn: last,
                pending_approval: holds.pending_approval,
                pending_input: holds.pending_input,
                manual_unsettle: meta.settled_override == Some(SettledOverride::Active),
                idle_days: (!meta.is_settled() && activity_known)
                    .then(|| now.saturating_sub(at) / DAY_MS),
            });
        }
        let mut omitted = Vec::new();
        if collapsed.len() > REVIEW_LIST_CAP {
            omitted.push(format!(
                "{} more running or just active threads are not listed; list_threads finds them",
                collapsed.len() - REVIEW_LIST_CAP
            ));
            collapsed.truncate(REVIEW_LIST_CAP);
        }
        let store = self.store.clone();
        Answer::Later(cx.unblock(move || {
            for candidate in &mut candidates {
                if !cold.contains(&candidate.thread.id) {
                    continue;
                }
                match stored_last_turn(&store, &candidate.thread.id) {
                    Ok(Some((last, count))) => {
                        redacted += count;
                        candidate.last_turn = Some(last);
                    }
                    Ok(None) if candidate.thread.last_activity_at.is_some() => {
                        without_enough_data += 1;
                    }
                    Ok(None) => {}
                    Err(error) => omitted.push(format!(
                        "the last turn of {} could not be read from the store: {error}",
                        candidate.thread.id
                    )),
                }
            }
            let dirty = dirty_states(
                candidates
                    .iter()
                    .filter_map(|candidate| candidate.thread.worktree.as_ref())
                    .map(|worktree| worktree.cwd.clone())
                    .chain(projects.iter().map(|(_, root)| root.clone())),
            );
            for worktree in candidates
                .iter_mut()
                .filter_map(|candidate| candidate.thread.worktree.as_mut())
            {
                worktree.read_dirty(&dirty);
            }
            let unattributed_dirty_worktrees = projects
                .iter()
                .filter(|(_, root)| {
                    matches!(dirty.get(root), Some(Ok(Some(true)))) && !thread_cwds.contains(root)
                })
                .map(|(project_id, root)| UnattributedWorktree {
                    project_id: project_id.clone(),
                    root: root.clone(),
                })
                .collect();
            let mut limit = candidates
                .iter()
                .filter_map(|candidate| candidate.last_turn.as_ref()?.said.as_ref())
                .map(String::len)
                .max()
                .unwrap_or(0);
            let mut shortened = false;
            while limit > LAST_MESSAGE_BYTES
                && candidates.iter().map(json_len).sum::<usize>() > RESPONSE_CAP
            {
                limit = (limit / 2).max(LAST_MESSAGE_BYTES);
                for candidate in &mut candidates {
                    let Some(last) = candidate.last_turn.as_mut() else {
                        continue;
                    };
                    let (end, cut) = tail(last.said.as_deref().unwrap_or_default(), limit);
                    if cut {
                        last.assistant_message = Some(fence(
                            &format!(
                                "end of the last assistant message of {}",
                                candidate.thread.id
                            ),
                            end,
                        ));
                        shortened = true;
                    }
                }
            }
            if shortened {
                omitted.push(format!(
                    "last assistant messages longer than {limit} bytes show only their end; \
                     read the thread for the rest"
                ));
            }
            let mut used = 0;
            let mut left_out = Vec::new();
            candidates.retain(|candidate| {
                let size = serde_json::to_vec(candidate).map_or(0, |bytes| bytes.len());
                if used + size > RESPONSE_CAP {
                    left_out.push(candidate.thread.id.clone());
                    return false;
                }
                used += size;
                true
            });
            if !left_out.is_empty() {
                let named = left_out.len().min(REVIEW_LIST_CAP);
                let unnamed = left_out.len() - named;
                omitted.push(format!(
                    "{} candidates did not fit the response budget; get_thread each of: {}{}",
                    left_out.len(),
                    left_out[..named].join(", "),
                    if unnamed > 0 {
                        format!(" and {unnamed} more, narrowed by scope or since")
                    } else {
                        String::new()
                    }
                ));
            }
            let project_id =
                shared_project(candidates.iter_mut().map(|candidate| &mut candidate.thread));
            to_json(&ReviewAnswer {
                project_id,
                candidates,
                collapsed,
                unattributed_dirty_worktrees,
                coverage: Coverage {
                    projects: projects.len(),
                    threads,
                    subagents,
                    without_enough_data,
                    window_since: since,
                },
                redacted,
                omitted,
            })
        }))
    }
}

fn respells(name: &str, id: &str) -> bool {
    let letters = |text: &str| -> String {
        text.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let name = letters(name);
    name == letters(id) || name == letters(id.rsplit('/').next().unwrap_or(id))
}

fn strip_env_values(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(fields) => {
            for (key, field) in fields.iter_mut() {
                if key == "env"
                    && let serde_json::Value::Array(vars) = field
                {
                    for var in vars {
                        match var {
                            serde_json::Value::Object(var) => {
                                var.remove("value");
                            }
                            serde_json::Value::Array(pair) if pair.len() == 2 => {
                                pair[1] = serde_json::Value::String(String::new());
                            }
                            _ => {}
                        }
                    }
                } else {
                    strip_env_values(field);
                }
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(strip_env_values),
        _ => {}
    }
}

fn redact_strings(value: &mut serde_json::Value) -> usize {
    match value {
        serde_json::Value::String(text) => {
            let (clean, count) = redact(text);
            *text = clean;
            count
        }
        serde_json::Value::Array(items) => items.iter_mut().map(redact_strings).sum(),
        serde_json::Value::Object(fields) => fields.values_mut().map(redact_strings).sum(),
        _ => 0,
    }
}

#[cfg(test)]
#[path = "observe_tests.rs"]
mod tests;

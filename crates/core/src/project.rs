use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

use agent::{OptionSelection, ProviderKind, ResumeCursor};
use serde::Deserialize;

use crate::control::Reach;
use crate::settings::{ProjectSort, Settings, acp_color_key};
use crate::settlement::AgentReport;

crate::serde_types! {
    pub struct Project @eq {
        id: String,
        name: String,
        root: PathBuf,
        = quick_chat: bool,
        ? icon_path: Option<PathBuf>,
        = permission_defaults: BTreeMap<String, String>,
        ? former_ids: Vec<String>,
        created_at: u64,
    }
}

impl Project {
    #[cfg(feature = "process")]
    pub fn from_root(root: PathBuf) -> Self {
        let name = project_name_from_root(&root);
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            root,
            quick_chat: false,
            icon_path: None,
            permission_defaults: BTreeMap::new(),
            former_ids: Vec::new(),
            created_at: now_secs(),
        }
    }
}

pub fn mentioned_project<'a>(projects: &'a [Project], id: &str) -> Option<&'a Project> {
    projects
        .iter()
        .find(|project| project.id == id)
        .or_else(|| {
            projects
                .iter()
                .find(|project| project.former_ids.iter().any(|former| former == id))
        })
}

pub fn project_name_from_root(root: &Path) -> String {
    root.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| root.display().to_string())
}

pub fn rebase_path(path: &Path, old_root: &Path, new_root: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(old_root).ok()?;
    Some(if rest.as_os_str().is_empty() {
        new_root.to_path_buf()
    } else {
        new_root.join(rest)
    })
}

crate::serde_types! {
    pub struct WorktreeInfo @eq {
        root_project_path: PathBuf,
        base: String,
        branch: String,
    }

    pub struct OwnedWorktree @eq {
        path: PathBuf,
        #[serde(flatten)]
        info: WorktreeInfo,
    }

    pub enum SettledOverride @eq @copy @snake {
        Settled,
        Active,
    }

    pub enum TitleOrigin @eq @copy @snake {
        Placeholder,
        Automatic,
        Given,
    }

    pub struct ForkOrigin @eq {
        thread_id: String,
        title: String,
        ? branch: Option<String>,
    }

    pub struct PendingRelay {
        from_provider: ProviderKind,
        ? from_model: Option<String>,
        ? from_profile: Option<String>,
        ? from_acp_agent: Option<String>,
        = from_options: Vec<OptionSelection>,
    }
}

fn stored_pending_fork<'de, D>(deserializer: D) -> Result<Option<agent::ForkPoint>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Whole(bool),
        Point(agent::ForkPoint),
    }
    Ok(match Stored::deserialize(deserializer)? {
        Stored::Whole(true) => Some(agent::ForkPoint::Tail),
        Stored::Whole(false) => None,
        Stored::Point(point) => Some(point),
    })
}

crate::serde_types! {
    pub struct SessionMeta {
        #[serde(deserialize_with = "crate::pull_request::drop_discovered_links")]
        = pull_requests: Vec<crate::pull_request::ThreadPullRequestLink>,
        ? pull_request_watches_paused: bool,
        ? pull_request_reviews: Vec<crate::pull_request::PullRequestReviewDraft>,
        ? pull_request_operations: Vec<crate::pull_request::PullRequestStackOperation>,
        id: String,
        title: String,
        ? title_origin: Option<TitleOrigin>,
        provider: ProviderKind,
        ? profile_id: Option<String>,
        cwd: PathBuf,
        = project_id: Option<String>,
        = model: Option<String>,
        ? archived_at: Option<u64>,
        ? settled_at: Option<u64>,
        ? settled_override: Option<SettledOverride>,
        ? unsettled_at: Option<u64>,
        ? auto_settle_disabled_at: Option<u64>,
        ? pinned_at: Option<u64>,
        ? pin_order: Option<String>,
        ? draft_text: Option<String>,
        ? worktree: Option<WorktreeInfo>,
        ? other_worktrees: Vec<OwnedWorktree>,
        = resume_cursor: Option<ResumeCursor>,
        ? pending_relay: Option<PendingRelay>,
        #[serde(deserialize_with = "stored_pending_fork")]
        ? pending_fork: Option<agent::ForkPoint>,
        ? fork_origin: Option<ForkOrigin>,
        ? moved_from: Option<PathBuf>,
        ? handoff_due: bool,
        ? session_transfer_from: Option<String>,
        ? imported_from: Option<String>,
        = option_selections: Vec<OptionSelection>,
        ? acp_agent_id: Option<String>,
        ? collaboration_id: Option<String>,
        ? dual: Option<crate::dual::Dual>,
        ? guide_for: Option<crate::collaboration::ModelRef>,
        ? parent_session_id: Option<String>,
        ? native_subagent: Option<String>,
        ? workflow_run: Option<String>,
        ? cancelled_at: Option<u64>,
        ? cut_off: Option<CutOff>,
        ? continued_on_restart: bool,
        ? turn_space: Option<String>,
        ? turn_reach: Option<Reach>,
        ? expectation: Option<ChildExpectation>,
        ? follow_up: Option<crate::control::FollowUp>,
        ? parked_at: Option<u64>,
        ? self_settle: Option<crate::control::SelfSettleGrant>,
        ? finished: Option<crate::control::FinishedWork>,
        ? started_by: Option<crate::control::StartedBy>,
        ? control_watches: Vec<crate::control::ControlWatch>,
        ? remote_parent: Option<crate::control::RemoteParent>,
        ? remote_children: Vec<crate::control::RemoteChild>,
        ? remote_watches: Vec<crate::control::RemoteWatch>,
        ? remote_dispatches: Vec<crate::control::RemoteDispatch>,
        ? lived_on: Vec<String>,
        ? terminal_runs: Vec<TerminalRun>,
        ? scheduled_wakes: Vec<agent::ScheduledWake>,
        created_at: u64,
        updated_at: u64,
    }

    pub struct TerminalRun @eq {
        terminal_id: u64,
        ? space: Option<String>,
        ? reach: Option<Reach>,
        ? label: Option<String>,
    }

    pub struct ChildExpectation @eq {
        state: AgentReport,
        opened_at: u64,
        ? delivered_item: Option<String>,
        ? reminded: bool,
        ? undelivered: Option<String>,
        ? undelivered_id: Option<String>,
    }

    pub struct CutOff @eq {
        at: u64,
        cause: CutOffCause,
        ? waiting: Option<CutOffWaiting>,
        ? background_only: bool,
        ? unsent: bool,
        ? continues_natively: bool,
        ? continues_on_restart: bool,
    }

    pub enum CutOffCause @copy @eq @snake {
        Quit,
        Restart,
        Unclean,
    }

    pub enum CutOffWaiting @copy @eq @snake {
        Approval,
        Question,
    }
}

impl ChildExpectation {
    pub fn opened(now_secs: u64) -> Self {
        Self {
            state: AgentReport::Expected,
            opened_at: now_secs,
            delivered_item: None,
            reminded: false,
            undelivered: None,
            undelivered_id: None,
        }
    }
}

impl SessionMeta {
    pub fn report(&self) -> AgentReport {
        self.expectation
            .as_ref()
            .map_or(AgentReport::None, |expectation| expectation.state)
    }
}

pub struct WorktreeSharing<'a> {
    paths: HashMap<PathBuf, Vec<&'a SessionMeta>>,
    branches: HashMap<&'a str, Vec<&'a SessionMeta>>,
}

impl<'a> WorktreeSharing<'a> {
    pub fn new(sessions: impl IntoIterator<Item = &'a SessionMeta>) -> Self {
        let mut sharing = Self {
            paths: HashMap::new(),
            branches: HashMap::new(),
        };
        for meta in sessions {
            for ancestor in meta.cwd.ancestors() {
                Self::add_owner(sharing.paths.entry(ancestor.to_owned()).or_default(), meta);
            }
            if let Some(worktree) = &meta.worktree {
                Self::add_owner(sharing.branches.entry(&worktree.branch).or_default(), meta);
            }
            for owned in &meta.other_worktrees {
                Self::add_owner(sharing.paths.entry(owned.path.clone()).or_default(), meta);
                Self::add_owner(
                    sharing.branches.entry(&owned.info.branch).or_default(),
                    meta,
                );
            }
        }
        sharing
    }

    fn add_owner(owners: &mut Vec<&'a SessionMeta>, meta: &'a SessionMeta) {
        if owners.len() < 2 && owners.iter().all(|other| other.id != meta.id) {
            owners.push(meta);
        }
    }

    pub fn is_shared(&self, meta: &SessionMeta) -> bool {
        meta.worktree
            .as_ref()
            .is_some_and(|worktree| self.is_used_elsewhere(meta, &meta.cwd, &worktree.branch))
    }

    pub fn is_used_elsewhere(&self, owner: &SessionMeta, path: &Path, branch: &str) -> bool {
        self.paths
            .get(path)
            .into_iter()
            .chain(self.branches.get(branch))
            .flatten()
            .any(|other| {
                other.id != owner.id
                    && (other.cwd.starts_with(path)
                        || other
                            .worktree
                            .as_ref()
                            .is_some_and(|worktree| worktree.branch == branch)
                        || other
                            .other_worktrees
                            .iter()
                            .any(|owned| owned.path == path || owned.info.branch == branch))
            })
    }
}

impl SessionMeta {
    pub fn is_settled(&self) -> bool {
        self.settled_override == Some(SettledOverride::Settled)
            || (self.settled_override.is_none() && self.settled_at.is_some())
    }

    pub fn pending_wakes(&self, running: bool) -> impl Iterator<Item = &agent::ScheduledWake> {
        let waits = !self.is_settled() && self.archived_at.is_none() && self.cancelled_at.is_none();
        let other = self
            .dual
            .as_ref()
            .map(|dual| (&dual.other.resume_cursor, &dual.other.scheduled_wakes));
        std::iter::once((&self.resume_cursor, &self.scheduled_wakes))
            .chain(other)
            .filter(move |(session, _)| waits && session.is_some())
            .flat_map(|(_, wakes)| wakes)
            .filter(move |wake| running || !wake.ends_with_process)
    }

    pub fn awaits_wake(&self, running: bool) -> bool {
        self.pending_wakes(running).next().is_some()
    }

    pub fn drop_lapsed_wakes(&mut self, now: u64) -> bool {
        let other = self
            .dual
            .as_mut()
            .map(|dual| &mut dual.other.scheduled_wakes);
        let mut dropped = false;
        for wakes in std::iter::once(&mut self.scheduled_wakes).chain(other) {
            let listed = wakes.len();
            wakes.retain(|wake| wake.recurring || wake.next_at.is_none_or(|at| at > now));
            dropped |= wakes.len() != listed;
        }
        dropped
    }

    pub fn is_subagent(&self) -> bool {
        self.parent_session_id.is_some() || self.native_subagent.is_some()
    }

    pub fn is_dispatched(&self) -> bool {
        self.parent_session_id.is_some() && self.native_subagent.is_none()
    }

    pub fn has_lead(&self) -> bool {
        self.is_dispatched() || self.remote_parent.is_some()
    }

    pub fn agents_elsewhere(&self) -> u32 {
        self.remote_children
            .iter()
            .filter(|child| {
                child.subagent && child.state == crate::control::RemoteChildState::Running
            })
            .count() as u32
    }

    pub fn stays_open(&self) -> bool {
        self.archived_at.is_some()
            || self.settled_override.is_some()
            || self.is_settled()
            || self.auto_settle_disabled_at.is_some()
            || self.pinned_at.is_some()
            || self.parent_session_id.is_some()
            || self.follow_up.is_some()
            || self.parked_at.is_some()
            || self.cut_off.is_some()
    }

    pub fn finished_work(&self) -> Option<crate::control::FinishedWork> {
        self.finished
            .filter(|work| work.turn_ended && !self.stays_open())
    }

    pub fn withdraw_turn_settle(&mut self) {
        self.finished = None;
        self.self_settle
            .take_if(|grant| grant.when == crate::control::SelfSettleWhen::EndOfTurn);
    }

    pub fn migrate_lifecycle(&mut self) {
        if self.settled_override.is_none() && self.settled_at.is_some() {
            self.settled_override = Some(SettledOverride::Settled);
        }
    }

    pub fn shares_worktree_with(&self, other: &SessionMeta) -> bool {
        let Some(worktree) = &self.worktree else {
            return false;
        };
        other.id != self.id
            && (other.cwd.starts_with(&self.cwd)
                || other
                    .worktree
                    .as_ref()
                    .is_some_and(|other| other.branch == worktree.branch))
    }

    pub fn provider_color_key(&self) -> String {
        if let Some(profile_id) = self
            .profile_id
            .as_deref()
            .filter(|id| !Settings::is_builtin_profile_id(id))
        {
            return profile_id.to_string();
        }
        if self.provider == ProviderKind::Acp
            && let Some(agent_id) = self.acp_agent_id.as_deref()
        {
            return acp_color_key(agent_id);
        }
        Settings::builtin_profile_id(self.provider).to_string()
    }

    #[cfg(feature = "process")]
    pub fn new(provider: ProviderKind, cwd: PathBuf, model: Option<String>) -> Self {
        let now = now_secs();
        macro_rules! session_meta {
            ([$($f:ident : $v:expr;)*] [$($z:ident)*]) => {
                Self { $($f: $v,)* $($z: Default::default(),)* }
            };
        }
        session_meta! {
            [
                id: uuid::Uuid::new_v4().to_string();
                title: format!("New {} session", provider.display_name());
                title_origin: Some(TitleOrigin::Placeholder);
                provider: provider;
                cwd: cwd;
                model: model;
                created_at: now;
                updated_at: now;
            ]
            [
                pull_requests pull_request_watches_paused pull_request_reviews
                pull_request_operations profile_id project_id archived_at settled_at
                settled_override unsettled_at auto_settle_disabled_at pinned_at pin_order
                draft_text worktree other_worktrees resume_cursor pending_relay pending_fork fork_origin
                moved_from handoff_due session_transfer_from imported_from option_selections
                acp_agent_id collaboration_id dual guide_for parent_session_id native_subagent workflow_run
                cancelled_at cut_off continued_on_restart turn_space turn_reach expectation follow_up parked_at
                self_settle finished started_by control_watches remote_parent remote_children remote_watches remote_dispatches lived_on terminal_runs
                scheduled_wakes
            ]
        }
    }
}

impl SessionMeta {
    pub fn each_reach(&mut self, change: impl FnMut(&mut Option<Reach>)) {
        std::iter::once(&mut self.turn_reach)
            .chain(self.terminal_runs.iter_mut().map(|run| &mut run.reach))
            .chain(self.control_watches.iter_mut().map(|w| &mut w.reach))
            .chain(self.remote_children.iter_mut().map(|c| &mut c.reach))
            .chain(self.remote_dispatches.iter_mut().map(|d| &mut d.reach))
            .for_each(change);
    }
}

pub fn descendant_session_ids<'a>(
    sessions: impl IntoIterator<Item = &'a SessionMeta>,
    root_id: &str,
) -> Vec<String> {
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut found = false;
    for meta in sessions {
        found |= meta.id == root_id;
        if let Some(parent) = meta.parent_session_id.as_deref() {
            children.entry(parent).or_default().push(&meta.id);
        }
    }
    if !found {
        return Vec::new();
    }
    let mut visited = HashSet::from([root_id]);
    let mut output = vec![root_id.to_owned()];
    let mut next = 0;
    while let Some(id) = output.get(next).cloned() {
        for &child in children.get(id.as_str()).into_iter().flatten() {
            if visited.insert(child) {
                output.push(child.to_owned());
            }
        }
        next += 1;
    }
    output
}

#[derive(Debug, Clone)]
pub struct ProjectGroup {
    pub project: Project,
    pub sessions: Vec<SessionMeta>,
}

pub fn group_sessions<'a>(
    projects: &[Project],
    sessions: impl IntoIterator<Item = &'a SessionMeta> + Clone,
    sort: ProjectSort,
    elsewhere: impl Fn(&Project) -> Option<u64>,
) -> Vec<ProjectGroup> {
    let mut groups: Vec<ProjectGroup> = projects
        .iter()
        .map(|project| {
            let sessions: Vec<SessionMeta> = sessions
                .clone()
                .into_iter()
                .filter(|s| s.project_id.as_deref() == Some(project.id.as_str()))
                .cloned()
                .collect();
            ProjectGroup {
                project: project.clone(),
                sessions,
            }
        })
        .collect();

    match sort {
        ProjectSort::RecentActivity => groups.sort_by_cached_key(|group| {
            let activity = group
                .sessions
                .iter()
                .map(|s| s.updated_at)
                .chain(elsewhere(&group.project))
                .max()
                .unwrap_or(group.project.created_at);
            (!group.project.quick_chat, Reverse(activity))
        }),
        ProjectSort::NameAsc => groups.sort_by_cached_key(|group| {
            (!group.project.quick_chat, group.project.name.to_lowercase())
        }),
    }
    groups
}

crate::serde_types! {
    pub struct IndexFile @default {
        = projects: Vec<Project>,
        = sessions: Vec<SessionMeta>,
    }
}

#[cfg(feature = "process")]
pub fn migrate_index(mut file: IndexFile) -> IndexFile {
    let mut root_to_id: std::collections::HashMap<PathBuf, String> = file
        .projects
        .iter()
        .map(|p| (p.root.clone(), p.id.clone()))
        .collect();

    for session in &mut file.sessions {
        if session
            .project_id
            .as_ref()
            .is_some_and(|id| file.projects.iter().any(|p| &p.id == id))
        {
            continue;
        }
        let root = session.cwd.clone();
        let project_id = if let Some(id) = root_to_id.get(&root) {
            id.clone()
        } else {
            let project = Project::from_root(root.clone());
            let id = project.id.clone();
            root_to_id.insert(root, id.clone());
            file.projects.push(project);
            id
        };
        session.project_id = Some(project_id);
    }
    file
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(all(test, feature = "process"))]
mod tests {
    use super::*;

    fn session_in(project_id: &str, updated_at: u64) -> SessionMeta {
        let mut meta = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/x"), None);
        meta.project_id = Some(project_id.to_string());
        meta.updated_at = updated_at;
        meta
    }

    #[test]
    fn provider_color_key_prefers_user_profile_then_acp_agent_then_builtin() {
        let mut meta = SessionMeta::new(ProviderKind::ClaudeCode, PathBuf::from("/x"), None);
        assert_eq!(meta.provider_color_key(), "claude");
        meta.profile_id = Some("claude".into());
        assert_eq!(meta.provider_color_key(), "claude");
        meta.profile_id = Some("work-claude".into());
        assert_eq!(meta.provider_color_key(), "work-claude");

        let mut acp = SessionMeta::new(ProviderKind::Acp, PathBuf::from("/x"), None);
        acp.acp_agent_id = Some("gemini".into());
        assert_eq!(acp.provider_color_key(), "acp:gemini");
    }

    #[test]
    fn worktree_is_shared_by_a_fork_in_its_cwd_but_not_by_a_sibling_directory() {
        let mut owner = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/wt/source"), None);
        owner.worktree = Some(WorktreeInfo {
            root_project_path: PathBuf::from("/repo"),
            base: "main".into(),
            branch: "tcode/source".into(),
        });
        let fork = SessionMeta::new(ProviderKind::Codex, owner.cwd.clone(), None);
        let nested = SessionMeta::new(ProviderKind::Codex, owner.cwd.join("crates/core"), None);
        let sibling = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/wt/source-2"), None);
        let checkout = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/repo"), None);

        assert!(WorktreeSharing::new([&owner, &fork]).is_shared(&owner));
        assert!(WorktreeSharing::new([&owner, &nested]).is_shared(&owner));
        assert!(!WorktreeSharing::new([&owner, &sibling]).is_shared(&owner));
        assert!(!WorktreeSharing::new([&owner, &checkout]).is_shared(&owner));
        assert!(!WorktreeSharing::new([&owner, &owner]).is_shared(&owner));
        let mut same_branch = sibling.clone();
        same_branch.worktree = owner.worktree.clone();
        assert!(WorktreeSharing::new([&owner, &same_branch]).is_shared(&owner));
        assert!(
            !WorktreeSharing::new([&owner, &fork]).is_shared(&fork),
            "a fork owns no worktree"
        );
    }

    #[test]
    fn group_sessions_keeps_quick_threads_above_projects_sorted_by_activity_or_name() {
        let project = |id: &str, name: &str, created_at| Project {
            id: id.into(),
            created_at,
            ..Project::from_root(PathBuf::from("/").join(name))
        };
        let projects = [
            project("p-old", "Old", 1),
            project("p-new", "New", 2),
            project("p-empty", "Empty", 15),
            Project {
                quick_chat: true,
                ..project("quick", "Scratch", 0)
            },
        ];
        let sessions = vec![
            session_in("p-old", 10),
            session_in("p-new", 100),
            session_in("p-new", 50),
            session_in("p-old", 20),
            session_in("quick", 5),
        ];

        let groups = group_sessions(&projects, &sessions, ProjectSort::RecentActivity, |_| None);
        let (quick, groups) = groups.split_first().unwrap();
        assert_eq!(quick.project.id, "quick");
        assert_eq!(groups[0].project.id, "p-new");
        assert_eq!(groups[1].project.id, "p-old");
        assert_eq!(groups[2].project.id, "p-empty");
        assert!(groups[2].sessions.is_empty());

        let by_name = group_sessions(&projects, &sessions, ProjectSort::NameAsc, |_| None);
        let (quick, by_name) = by_name.split_first().unwrap();
        assert_eq!(quick.project.id, "quick");
        assert_eq!(by_name[0].project.name, "Empty");
        assert_eq!(by_name[1].project.name, "New");
        assert_eq!(by_name[2].project.name, "Old");
    }

    #[test]
    fn what_branch_discovery_stored_is_dropped_as_the_thread_is_read() {
        let link = |number: u64, source: &str| {
            serde_json::json!({
                "key": {"host": "github.com", "repository": "sample/project", "number": number},
                "source": source,
                "url": format!("https://github.com/sample/project/pull/{number}"),
                "linked_at": 1
            })
        };
        let stored = serde_json::json!({
            "id": "legacy", "title": "Legacy", "provider": "codex",
            "cwd": "/work", "created_at": 1, "updated_at": 2,
            "pull_requests": [
                link(1, "manual"),
                link(2, "created"),
                link(3, "agent"),
                link(4, "stack"),
                {"key": {"host": "github.com", "repository": "sample/project", "number": 5},
                 "source": "dismissed"},
                link(6, "opened")
            ],
            "branch_pull_request": {
                "key": {"host": "github.com", "repository": "sample/project", "number": 7},
                "url": "https://github.com/sample/project/pull/7"
            }
        });
        let meta: SessionMeta = serde_json::from_value(stored).unwrap();
        let kept: Vec<_> = meta
            .pull_requests
            .iter()
            .map(|link| (link.key.number, link.source))
            .collect();
        use crate::pull_request::PullRequestSource::*;
        assert_eq!(
            kept,
            [
                (1, Manual),
                (3, Agent),
                (4, Stack),
                (5, Dismissed),
                (6, Opened)
            ]
        );
        let malformed = serde_json::json!({
            "id": "legacy", "title": "Legacy", "provider": "codex",
            "cwd": "/work", "created_at": 1, "updated_at": 2,
            "pull_requests": [{"source": "manual"}]
        });
        assert!(
            serde_json::from_value::<SessionMeta>(malformed).is_err(),
            "only discovery's links are dropped; an unreadable link still fails the thread"
        );
    }

    #[test]
    fn session_metadata_preserves_legacy_defaults_and_persisted_options() {
        let legacy = serde_json::json!({
            "id": "legacy", "title": "Legacy", "provider": "codex",
            "cwd": "/work", "forked_from": "source", "created_at": 1, "updated_at": 2,
            "checkpoints": [{"turn": 2, "commit": "deadbeef", "event_offset": 7}],
            "approval_mode": "read_only",
            "started_by": {"thread_id": "lead", "request_id": "start-1"}
        });
        let meta: SessionMeta = serde_json::from_value(legacy).unwrap();
        assert_eq!(meta.pending_fork, None);
        assert_eq!(meta.parent_session_id, None);
        assert_eq!(meta.remote_parent, None);
        assert!(meta.remote_children.is_empty());
        assert!(meta.terminal_runs.is_empty());
        assert_eq!(meta.started_by.as_ref().unwrap().machine, None);
        assert_eq!(meta.native_subagent, None);
        assert_eq!(meta.archived_at, None);
        assert_eq!(meta.worktree, None);
        assert_eq!(meta.cut_off, None);
        let json = serde_json::to_value(&meta).unwrap();
        for omitted in [
            "pending_fork",
            "parent_session_id",
            "native_subagent",
            "archived_at",
            "worktree",
            "remote_parent",
            "remote_children",
            "terminal_runs",
            "cut_off",
        ] {
            assert!(json.get(omitted).is_none(), "unexpected field: {omitted}");
        }

        for (stored, point) in [
            (serde_json::json!(true), Some(agent::ForkPoint::Tail)),
            (serde_json::json!(false), None),
            (
                serde_json::json!({"before": {"checkpoint_id": "prompt-2"}}),
                Some(agent::ForkPoint::Before {
                    checkpoint_id: "prompt-2".into(),
                }),
            ),
        ] {
            let meta: SessionMeta = serde_json::from_value(serde_json::json!({
                "id": "fork", "title": "Fork", "provider": "codex", "cwd": "/work",
                "created_at": 1, "updated_at": 2, "pending_fork": stored,
            }))
            .unwrap();
            assert_eq!(meta.pending_fork, point);
        }

        let mut meta = meta;
        meta.cut_off = Some(CutOff {
            at: 1_700_000_000_000,
            cause: CutOffCause::Unclean,
            waiting: Some(CutOffWaiting::Approval),
            background_only: false,
            unsent: false,
            continues_natively: true,
            continues_on_restart: true,
        });
        let json = serde_json::to_value(&meta).unwrap();
        assert_eq!(
            json["cut_off"],
            serde_json::json!({
                "at": 1_700_000_000_000_u64, "cause": "unclean", "waiting": "approval",
                "continues_natively": true, "continues_on_restart": true,
            })
        );

        let owing = |terminal_runs: serde_json::Value| {
            serde_json::json!({
                "id": "owing", "title": "Owing", "provider": "codex", "cwd": "/work",
                "created_at": 1, "updated_at": 2, "terminal_runs": terminal_runs,
            })
        };
        let runs = serde_json::json!([
            {"terminal_id": 1_766_563_201_u64},
            {"terminal_id": 1_766_563_202_u64, "space": "guests"},
            {"terminal_id": 1_766_563_203_u64, "label": "CI on #7"}
        ]);
        let meta: SessionMeta = serde_json::from_value(owing(runs.clone())).unwrap();
        assert_eq!(
            meta.terminal_runs,
            [
                TerminalRun {
                    terminal_id: 1_766_563_201,
                    space: None,
                    reach: None,
                    label: None,
                },
                TerminalRun {
                    terminal_id: 1_766_563_202,
                    space: Some("guests".into()),
                    reach: None,
                    label: None,
                },
                TerminalRun {
                    terminal_id: 1_766_563_203,
                    space: None,
                    reach: None,
                    label: Some("CI on #7".into()),
                },
            ]
        );
        assert_eq!(serde_json::to_value(&meta).unwrap()["terminal_runs"], runs);
    }
}

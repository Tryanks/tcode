use std::path::PathBuf;

use agent::{AgentEvent, ProviderKind};

use crate::{
    project::SessionMeta,
    pull_request::{
        Mergeability, PullRequestKey, PullRequestSnapshot, PullRequestSource,
        PullRequestStackState, PullRequestState, ThreadPullRequestLink,
    },
    session::StoredEvent,
};

pub fn meta(id: &str, provider: ProviderKind, project_id: Option<&str>) -> SessionMeta {
    SessionMeta {
        pull_requests: Vec::new(),
        pull_request_watches_paused: false,
        pull_request_reviews: Vec::new(),
        pull_request_operations: Vec::new(),
        id: id.into(),
        title: id.into(),
        title_origin: None,
        provider,
        profile_id: None,
        cwd: PathBuf::from("/tmp"),
        project_id: project_id.map(str::to_owned),
        model: None,
        archived_at: None,
        settled_at: None,
        settled_override: None,
        unsettled_at: None,
        auto_settle_disabled_at: None,
        pinned_at: None,
        pin_order: None,
        draft_text: None,
        worktree: None,
        other_worktrees: Vec::new(),
        resume_cursor: None,
        pending_relay: None,
        pending_fork: None,
        fork_origin: None,
        moved_from: None,
        handoff_due: false,
        session_transfer_from: None,
        imported_from: None,
        option_selections: Vec::new(),
        acp_agent_id: None,
        collaboration_id: None,
        dual: None,
        guide_for: None,
        parent_session_id: None,
        native_subagent: None,
        workflow_run: None,
        cancelled_at: None,
        cut_off: None,
        continued_on_restart: false,
        turn_space: None,
        turn_reach: None,
        expectation: None,
        follow_up: None,
        parked_at: None,
        self_settle: None,
        finished: None,
        started_by: None,
        control_watches: Vec::new(),
        remote_parent: None,
        remote_children: Vec::new(),
        remote_watches: Vec::new(),
        remote_dispatches: Vec::new(),
        lived_on: Vec::new(),
        terminal_runs: Vec::new(),
        scheduled_wakes: Vec::new(),
        created_at: 0,
        updated_at: 0,
    }
}

pub fn stored(ts: u64, event: AgentEvent) -> StoredEvent {
    StoredEvent {
        origin: None,
        author: None,
        sender: None,
        delivery: None,
        ts: Some(ts),
        event,
        elided: None,
    }
}

pub fn pr_link(repo: &str, number: u64, state: PullRequestState) -> ThreadPullRequestLink {
    ThreadPullRequestLink {
        key: PullRequestKey::new("github.com", repo, number),
        source: PullRequestSource::Manual,
        url: format!("https://github.com/{repo}/pull/{number}"),
        linked_at: Some(1),
        snapshot: Some(PullRequestSnapshot {
            state,
            title: format!("PR #{number}"),
            head_branch: format!("branch-{number}"),
            base_branch: "main".into(),
            is_draft: false,
            updated_at: None,
            synced_at: 1,
            closed_at: None,
            merged_at: None,
            author: None,
            additions: Some(0),
            deletions: Some(0),
            changed_files: Some(0),
            review_decision: None,
            checks_state: None,
            mergeability: Mergeability::Clean,
        }),
        stack: PullRequestStackState::Unknown,
        sync_error: None,
        watch: None,
    }
}

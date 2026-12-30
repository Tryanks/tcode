use std::path::PathBuf;

use agent::ProviderKind;
use tcode_core::{
    project::{Project, SessionMeta},
    session::StoredEvent,
};

use crate::{
    EventEnvelope, ForkAvailability, IndexSnapshot, IndexSummary, ServerEvent, SessionActivity,
    SessionStatus, Topic,
};

pub mod cmd {
    use std::path::PathBuf;

    use agent::{ApprovalDecision, ProviderKind};
    use serde_json::Value;

    use crate::{Command, SettingsPatch, TurnDue};

    pub fn send(id: &str, text: &str) -> Command {
        Command::SendTurn {
            session_id: id.into(),
            text: text.into(),
            attachment_paths: Vec::new(),
        }
    }

    pub fn steer(id: &str, text: &str) -> Command {
        Command::Steer {
            session_id: id.into(),
            text: text.into(),
            attachment_paths: Vec::new(),
        }
    }

    pub fn schedule(id: &str, text: &str, due: TurnDue) -> Command {
        Command::ScheduleTurn {
            session_id: id.into(),
            text: text.into(),
            attachment_paths: Vec::new(),
            due,
        }
    }

    pub fn confirm_relay(id: &str, text: &str) -> Command {
        Command::ConfirmRelayAndSend {
            session_id: id.into(),
            text: text.into(),
            attachment_paths: Vec::new(),
        }
    }

    pub fn set_model(
        id: &str,
        provider: ProviderKind,
        model: Option<&str>,
        profile: Option<&str>,
    ) -> Command {
        Command::SetActiveModel {
            session_id: id.into(),
            provider,
            model: model.map(str::to_owned),
            profile_id: profile.map(str::to_owned),
        }
    }

    pub fn set_option(id: &str, key: &str, value: Option<Value>) -> Command {
        Command::SetActiveOption {
            session_id: id.into(),
            id: key.into(),
            value,
        }
    }

    pub fn patch(patch: SettingsPatch) -> Command {
        Command::PatchSettings { patch }
    }

    pub fn respond_approval(id: &str, req: &str, decision: ApprovalDecision) -> Command {
        Command::RespondApproval {
            session_id: id.into(),
            request_id: req.into(),
            decision,
        }
    }

    pub fn create_project(root: impl Into<PathBuf>) -> Command {
        Command::CreateProject { root: root.into() }
    }

    pub fn start_draft(project_id: &str, cwd: PathBuf) -> Command {
        Command::StartDraft {
            project_id: project_id.into(),
            cwd,
        }
    }

    pub fn interrupt(id: &str) -> Command {
        Command::Interrupt {
            session_id: id.into(),
        }
    }

    pub fn archive(id: &str) -> Command {
        Command::ArchiveSession {
            session_id: id.into(),
        }
    }

    pub fn delete(id: &str) -> Command {
        Command::DeleteSession {
            session_id: id.into(),
            remove_worktree: false,
        }
    }

    pub fn settle(id: &str) -> Command {
        Command::SettleSession {
            session_id: id.into(),
        }
    }

    pub fn drop_queued(id: &str, qid: u64) -> Command {
        Command::DropQueued {
            session_id: id.into(),
            id: qid,
        }
    }

    pub fn steer_queued(id: &str, qid: u64) -> Command {
        Command::SteerQueued {
            session_id: id.into(),
            id: qid,
        }
    }
}

pub fn envelope(topic: Topic, event: ServerEvent) -> EventEnvelope {
    EventEnvelope {
        request_id: None,
        topic,
        event,
    }
}

pub fn session_topic(id: &str) -> Topic {
    Topic::SessionEvents {
        session_id: id.into(),
    }
}

pub fn status_topic(id: &str) -> Topic {
    Topic::SessionStatus {
        session_id: id.into(),
    }
}

pub fn index_snapshot(projects: Vec<Project>, sessions: Vec<SessionMeta>) -> ServerEvent {
    ServerEvent::IndexSnapshot(IndexSnapshot {
        summary: IndexSummary::default(),
        sessions,
        projects,
    })
}

pub fn session_snapshot(records: Vec<StoredEvent>, total_turns: u64) -> ServerEvent {
    let total = records.len() as u64;
    ServerEvent::SessionSnapshot {
        from: 0,
        end: total,
        records,
        total,
        total_turns,
        truncated: false,
    }
}

pub fn session_activity() -> SessionActivity {
    SessionActivity {
        working: false,
        turn_running: false,
        background: Default::default(),
        unsettled: 0,
        wakes: Default::default(),
        waiting_for_approval: false,
        waiting_for_input: false,
        asking: Vec::new(),
        settle_blocked: false,
        failed: false,
        unread: false,
        last_activity_at: None,
        fork: ForkAvailability::Available,
        agent: None,
        latest_activity: None,
        held_messages: 0,
    }
}

pub fn session_status(id: &str, provider: ProviderKind) -> SessionStatus {
    SessionStatus {
        session_id: id.into(),
        title: id.into(),
        cwd: PathBuf::from("/tmp"),
        attachments_dir: PathBuf::from("/tmp"),
        provider,
        requested_model: None,
        requested_profile_id: None,
        acp_agent_id: None,
        collaboration_id: None,
        project_id: None,
        queued_messages: Vec::new(),
        background_tasks: Vec::new(),
        scheduled_wakes: Vec::new(),
        native_subagents: Vec::new(),
        workflow_runs: Vec::new(),
        review_comment_drafts: Vec::new(),
        terminals: Vec::new(),
        command_terminals: Vec::new(),
        active_terminal_id: None,
        terminal_splits: Vec::new(),
        terminal_contexts: Vec::new(),
        terminal_open: false,
        terminal_height: 240.,
        delivery_in_flight: None,
        activity: session_activity(),
        preparing_turn: false,
        stopping: false,
        stopping_since: None,
        turn_retry: None,
        goal: None,
        prompt_suggestion: None,
        goal_control: None,
        manual_compaction: false,
        side_questions: false,
        harness_option_labels: false,
        background_control: None,
        rewind: None,
        fork_at: None,
        queue_held: false,
        checkout_blocked: false,
        conversation_read_only: false,
        terminal_limit_reached: false,
        terminal_split_available: false,
        usage: None,
        context_window: None,
        running_turn: None,
        pending_approvals: Vec::new(),
        pending_user_input: None,
        child_requests: Vec::new(),
        steering_supported: false,
        provider_option_descriptors: Vec::new(),
        provider_option_selections: Vec::new(),
        provider_option_unconfirmed: Vec::new(),
        provider_option_requested_selections: Vec::new(),
        running_model: None,
        model_unconfirmed: false,
        provider_commands: Vec::new(),
        git_branch: None,
        branches: Vec::new(),
        draft: false,
        draft_workspace: Default::default(),
        worktree: None,
        preparing_worktree: false,
        relay_confirmation: None,
        model_pending_restart: false,
        options_pending_restart: false,
        injected_tools: None,
        control: None,
        dual: None,
    }
}

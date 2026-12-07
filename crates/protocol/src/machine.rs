use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum MachineRequest {
    Ping,
    Control {
        caller: MachineCaller,
        tool: String,
        args: serde_json::Value,
    },
    Callback {
        thread_id: String,
        from_thread_id: String,
        from_title: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        report: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<tcode_core::control::RemoteChildState>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        watch: Option<String>,
    },
    ReportTaken {
        child_thread_id: String,
    },
    MovePreflight {
        project_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root: Option<String>,
        thread_ids: Vec<String>,
    },
    MoveBegin {
        move_id: String,
        project_name: String,
        root: String,
        git: bool,
        thread_ids: Vec<String>,
        parts: Vec<MovePart>,
    },
    MoveChunk {
        move_id: String,
        part: String,
        offset: u64,
        #[serde(with = "crate::wire::base64_bytes")]
        bytes: Vec<u8>,
    },
    MoveCommit {
        move_id: String,
    },
    MoveAbort {
        move_id: String,
    },
    MoveStatus {
        move_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineRequestKind {
    Ping,
    Thread,
    Reply,
    Project,
}

impl MachineRequest {
    pub fn kind(&self) -> MachineRequestKind {
        match self {
            Self::Ping => MachineRequestKind::Ping,
            Self::Control { .. } => MachineRequestKind::Thread,
            Self::Callback { .. } | Self::ReportTaken { .. } => MachineRequestKind::Reply,
            Self::MovePreflight { .. }
            | Self::MoveBegin { .. }
            | Self::MoveChunk { .. }
            | Self::MoveCommit { .. }
            | Self::MoveAbort { .. }
            | Self::MoveStatus { .. } => MachineRequestKind::Project,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineCaller {
    pub thread_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovePart {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum MachineResponse {
    Pong,
    Control(serde_json::Value),
    Done,
    MovePreflight { default_root: String },
    MoveBegun { received: Vec<(String, u64)> },
    MoveProgress { received: u64 },
    MoveCommitted { project_id: String },
    MoveState(MoveState),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum MoveState {
    Unknown,
    Staging,
    Committed { project_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectMovePreview {
    pub default_root: String,
    pub git: bool,
    pub branches: u32,
    pub bytes: u64,
    pub dirty_checkouts: u32,
    pub threads: u32,
    pub archived_threads: u32,
    pub ignored_files: Vec<String>,
    pub blockers: Vec<MoveBlocker>,
    pub relayed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum MoveBlocker {
    QuickChat,
    InsideRepository,
    ThreadsRunning(u32),
    PendingApprovals(u32),
    QueuedMessages(u32),
    TerminalsOpen(u32),
    MergeInProgress { path: String },
    MissingCheckout { thread: String, path: String },
    TargetRefuses,
    TargetUnreachable,
    TargetVersion,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectMovesState {
    pub moving: Vec<ProjectMoveStatus>,
    pub ended: Vec<EndedProjectMove>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndedProjectMove {
    pub move_id: String,
    pub project_id: String,
    pub project_name: String,
    pub machine: String,
    pub thread_ids: Vec<String>,
    pub outcome: MoveOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum MoveOutcome {
    Moved,
    Cancelled { forced: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectMoveStatus {
    pub move_id: String,
    pub project_id: String,
    pub machine: String,
    pub phase: MovePhase,
    pub done: u64,
    pub total: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub commit_unknown: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<MovePause>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "content", rename_all = "snake_case")]
pub enum MovePause {
    Unreachable,
    Refused,
    NoGroup,
    Version,
    NotMember,
    Failed { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MovePhase {
    Preparing,
    SendingCode,
    SendingThreads,
    Committing,
    Paused,
    Cancelling,
}

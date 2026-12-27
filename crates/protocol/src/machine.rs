crate::wire::wire_types! {
    pub enum MachineRequest @tagged {
        Ping,
        Control { caller: MachineCaller, tool: String, args: serde_json::Value },
        Callback {
            thread_id: String, from_thread_id: String, from_title: String, text: String,
            ? report: String, ? state: tcode_core::control::RemoteChildState, ? watch: String,
            ? id: String, ? request_id: String, ? asks: String, ? turn: tcode_core::control::TurnRef,
        },
        ReportTaken { child_thread_id: String, ? report: String },
        ChildOp { id: String, thread_id: String, lead_thread_id: String, op: tcode_core::control::OwedOp },
        Moved { thread_id: String, machine: String },
        MovePreflight { project_name: String, ? root: String, thread_ids: Vec<String> },
        MoveBegin { move_id: String, project_name: String, root: String, git: bool, thread_ids: Vec<String>, parts: Vec<MovePart>, ? project_id: String, * former_ids: String },
        MoveChunk { move_id: String, part: String, offset: u64, #[serde(with = "crate::wire::base64_bytes")] bytes: Vec<u8> },
        MoveCommit { move_id: String },
        MoveAbort { move_id: String },
        MoveStatus { move_id: String },
    }
    pub enum MachineRequestKind @copy @plain { Ping, Thread, Reply, Project }
    pub struct MachineCaller { pub thread_id: String, pub title: String, ? pub request_id: String }
    pub struct MovePart { pub name: String, pub size: u64, pub sha256: String }
    pub enum MachineResponse @tagged {
        Pong,
        Control(serde_json::Value),
        Done,
        Lapsed,
        Moved { machine: String },
        MovePreflight { default_root: String },
        MoveBegun { received: Vec<(String, u64)> },
        MoveProgress { received: u64 },
        MoveCommitted { project_id: String },
        MoveState(MoveState),
    }
    pub enum MoveState @tagged { Unknown, Staging, Committed { project_id: String } }
    pub struct ProjectMovePreview {
        pub default_root: String, pub git: bool, pub branches: u32, pub bytes: u64,
        pub dirty_checkouts: u32, pub threads: u32, pub archived_threads: u32,
        pub ignored_files: Vec<String>, pub blockers: Vec<MoveBlocker>, pub relayed: bool,
    }
    pub enum MoveBlocker @tagged {
        QuickChat, InsideRepository, ThreadsRunning(u32), PendingApprovals(u32),
        QueuedMessages(u32), TerminalsOpen(u32), MergeInProgress { path: String },
        MissingCheckout { thread: String, path: String }, TargetRefuses, TargetUnreachable, TargetVersion,
    }
    pub struct ProjectMovesState { pub moving: Vec<ProjectMoveStatus>, pub ended: Vec<EndedProjectMove> }
    pub struct EndedProjectMove { pub move_id: String, pub project_id: String, pub project_name: String, pub machine: String, pub thread_ids: Vec<String>, pub outcome: MoveOutcome }
    pub enum MoveOutcome @copy @tagged { Moved, Cancelled { forced: bool } }
    pub struct ProjectMoveStatus { pub move_id: String, pub project_id: String, pub machine: String, pub phase: MovePhase, pub done: u64, pub total: u64, ! pub commit_unknown: bool, ? pub paused: MovePause }
    pub enum MovePause @tagged { Unreachable, Refused, NoGroup, Version, NotMember, Failed { message: String } }
    pub enum MovePhase @copy @snake { Preparing, SendingCode, SendingThreads, Committing, Paused, Cancelling }
}

impl MachineRequest {
    pub fn kind(&self) -> MachineRequestKind {
        match self {
            Self::Ping => MachineRequestKind::Ping,
            Self::Control { .. } => MachineRequestKind::Thread,
            Self::Callback { .. }
            | Self::ReportTaken { .. }
            | Self::ChildOp { .. }
            | Self::Moved { .. }
            | Self::MoveAbort { .. }
            | Self::MoveStatus { .. } => MachineRequestKind::Reply,
            Self::MovePreflight { .. }
            | Self::MoveBegin { .. }
            | Self::MoveChunk { .. }
            | Self::MoveCommit { .. } => MachineRequestKind::Project,
        }
    }
}

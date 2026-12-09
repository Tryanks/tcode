use agent::FileChangeKind;
use tcode_core::{
    pull_request::{PullRequestMergeMethod, PullRequestState, StackRebaseFailure},
    session::ReviewSide,
};

pub const MAX_PULL_REQUEST_MEDIA_BYTES: usize = crate::MAX_LINE_BYTES / 4 * 3;
pub type PullRequestActor = tcode_core::pull_request::PullRequestAuthor;

pub fn max_pull_request_media_bytes(mime: &str, validator: Option<&str>) -> usize {
    let empty = crate::HostMessage::QueryResult {
        id: u64::MAX,
        result: Ok(crate::QueryResponse::PullRequest {
            response: Box::new(PullRequestReadResponse::Media(PullRequestMedia::Image {
                bytes: Vec::new(),
                mime: mime.to_owned(),
                validator: validator.map(str::to_owned),
                expires_at: u64::MAX,
            })),
            fresh_for: u64::MAX,
        }),
    };
    let envelope = crate::encode_line(&empty).map_or(crate::MAX_LINE_BYTES, |line| line.len());
    crate::MAX_LINE_BYTES.saturating_sub(envelope) / 4 * 3
}

crate::wire::wire_types! {
    pub enum PullRequestRead @tagged {
        Files { cursor: Option<String> },
        FileText { revision: String, path: String },
        Conversation,
        ThreadReplies { thread_id: String, after: String },
        ViewedFiles,
        Media { url: String, validator: Option<String> },
        LabelCandidates,
        ReviewerCandidates,
        ActionState,
        StackState { rebase: bool },
    }
    pub struct PullRequestFiles { pub base: String, pub head: String, pub files: Vec<PullRequestFile>, pub next_cursor: Option<String>, pub complete: bool, pub changed_files: Option<u64> }
    pub struct PullRequestFile { pub path: String, pub previous_path: Option<String>, pub kind: FileChangeKind, pub additions: Option<u64>, pub deletions: Option<u64>, pub patch: PullRequestPatch, pub url: Option<String> }
    pub enum PullRequestPatch @tagged { Hunks(String), Binary, Oversized, Withheld }
    pub enum PullRequestFileText @tagged { Text(String), Binary, Oversized, Missing }
    pub enum PullRequestReactionContent @copy @hash @snake { ThumbsUp, ThumbsDown, Laugh, Hooray, Confused, Heart, Rocket, Eyes }
    pub struct PullRequestReaction { pub content: PullRequestReactionContent, pub count: u64, pub viewer_reacted: bool }
    pub enum PullRequestReviewState @copy @snake { Approved, ChangesRequested, Commented, Dismissed, Pending }
    pub struct PullRequestComment { pub id: String, pub author: Option<PullRequestActor>, pub body: String, pub created_at: String, pub edited_at: Option<String>, pub url: Option<String>, pub review_state: Option<PullRequestReviewState>, pub reactions: Vec<PullRequestReaction>, pub viewer_can_update: bool, pub viewer_can_react: bool }
    pub struct PullRequestReviewAnchor { pub revision: String, pub path: String, pub side: ReviewSide, pub start_line: u32, pub end_line: u32 }
    pub struct PullRequestReviewThread { pub id: String, pub path: String, pub resolved: bool, pub outdated: bool, pub anchor: Option<PullRequestReviewAnchor>, pub diff_hunk: Option<String>, pub comments: Vec<PullRequestComment>, pub total_comments: u64, pub replies_after: Option<String>, pub viewer_can_reply: bool, pub viewer_can_resolve: bool }
    pub struct PullRequestConversation { pub description: PullRequestComment, pub comments: Vec<PullRequestComment>, pub threads: Vec<PullRequestReviewThread>, pub complete: bool, pub account: String, pub permissions: PullRequestPermissions, pub labels: Vec<PullRequestLabel>, pub reviewers: Vec<PullRequestReviewerState>, pub capabilities: PullRequestCapabilities }
    pub struct PullRequestCapabilities @copy {
        pub reply: bool, pub resolve: bool, pub reactions: bool, pub labels: bool, pub request_changes: bool,
        pub draft: bool, pub reopen: bool, pub auto_merge: bool, pub update_branch: bool, pub update_merge: bool,
        pub revert: bool, pub host_viewed_marks: bool, pub merge_message: bool,
    }
    pub struct PullRequestPermissions @default { pub update: bool, pub verdicts: Vec<PullRequestReviewVerdict>, pub label: bool, pub request_reviewers: bool }
    pub struct PullRequestLabel { pub id: String, pub name: String, pub color: Option<String>, pub description: Option<String> }
    pub struct PullRequestReviewerState { pub reviewer: PullRequestReviewer, pub avatar_url: Option<String>, pub verdict: Option<PullRequestReviewState> }
    pub struct PullRequestThreadReplies { pub comments: Vec<PullRequestComment>, pub after: Option<String> }
    pub enum PullRequestViewedState @copy @snake { Viewed, Unviewed, Dismissed }
    pub struct PullRequestViewedFiles { pub files: Vec<(String, PullRequestViewedState)>, pub complete: bool }
    pub enum PullRequestMedia @tagged {
        Image { #[serde(with = "crate::wire::base64_bytes")] bytes: Vec<u8>, mime: String, validator: Option<String>, expires_at: u64 },
        NotModified { expires_at: u64 },
        External { mime: String },
        Unsupported,
    }
    pub struct PullRequestLabelCandidate { pub id: String, pub name: String, pub color: Option<String>, pub description: Option<String>, pub applied: bool }
    pub struct PullRequestLabelCandidates { pub labels: Vec<PullRequestLabelCandidate>, pub complete: bool }
    pub enum PullRequestReviewerKind @copy @snake { User, Team }
    pub struct PullRequestReviewer { pub id: String, pub login: String, pub kind: PullRequestReviewerKind }
    pub struct PullRequestReviewerCandidate { pub reviewer: PullRequestReviewer, pub name: Option<String>, pub avatar_url: Option<String>, pub requested: bool }
    pub struct PullRequestReviewerCandidates { pub reviewers: Vec<PullRequestReviewerCandidate>, pub complete: bool }
    pub enum PullRequestMergeState @copy @snake { Clean, Unstable, HasHooks, Blocked, Behind, Dirty, Draft, Unknown }
    pub struct PullRequestActionState {
        pub head: String, pub merge_state: PullRequestMergeState, pub behind_by: Option<u64>, pub merge_queue: bool,
        pub merge_methods: Vec<PullRequestMergeMethod>, pub auto_merge_allowed: bool, pub auto_merge: Option<PullRequestMergeMethod>,
        pub queued: bool, pub queue_position: Option<u32>, pub failing_checks: Vec<String>, pub pending_checks: u32,
        pub can_update: bool, pub can_update_branch: bool, pub can_merge: bool, pub capabilities: PullRequestCapabilities,
    }
    pub struct PullRequestStackActionState { pub stack: u64, pub base: String, pub layers: Vec<PullRequestStackLayerState>, pub merge_methods: Vec<PullRequestMergeMethod>, pub merge_queue: bool, pub can_merge: bool, pub git_identity: Option<bool> }
    pub struct PullRequestStackLayerState { pub number: u64, pub title: String, pub head_branch: String, pub head: Option<String>, pub state: PullRequestState, pub draft: bool, pub push: Option<PullRequestStackPushAccess> }
    pub enum PullRequestStackPushAccess @copy @snake { Write, MaintainerCanModify, Denied }
    pub struct PullRequestStackHead { pub number: u64, pub head: String }
    pub enum PullRequestReadResponse @tagged {
        Files(PullRequestFiles), FileText(PullRequestFileText), Conversation(Box<PullRequestConversation>),
        ThreadReplies(PullRequestThreadReplies), ViewedFiles(PullRequestViewedFiles), Media(PullRequestMedia),
        LabelCandidates(PullRequestLabelCandidates), ReviewerCandidates(PullRequestReviewerCandidates),
        ActionState(PullRequestActionState), StackState(PullRequestStackActionState),
    }
    pub enum PullRequestReviewVerdict @copy @snake { Comment, Approve, RequestChanges }
    pub enum PullRequestAction @tagged {
        Comment { body: String },
        SubmitReview { verdict: PullRequestReviewVerdict, head: String },
        ReplyToThread { thread_id: String, body: String },
        ResolveThread { thread_id: String, resolved: bool },
        React { subject_id: String, content: PullRequestReactionContent, reacted: bool },
        EditComment { comment_id: String, body: String },
        Edit { title: Option<String>, body: Option<String> },
        SetLabels { add: Vec<String>, remove: Vec<String> },
        SetReviewers { add: Vec<PullRequestReviewer>, remove: Vec<PullRequestReviewer> },
        ReadyForReview, ConvertToDraft, Close, Reopen, Revert,
        UpdateBranch { head: String, rebase: bool },
        Merge { head: String, method: PullRequestMergeMethod, auto: bool, remove_credits: bool },
        DisableAutoMerge,
        MergeStack { stack: u64, heads: Vec<PullRequestStackHead>, method: PullRequestMergeMethod },
        RebaseStack { stack: u64, heads: Vec<PullRequestStackHead> },
    }
    pub enum PullRequestActionResult @tagged {
        Applied,
        Rejected(PullRequestRejection),
        Partial { applied: Vec<String>, unapplied: Vec<String>, failure: Box<PullRequestActionResult> },
        Uncertain,
        UpToDate,
        Queued { position: Option<u32> },
        AutoMergeEnabled { method: PullRequestMergeMethod },
        Opened { number: u64, url: String },
        Pending { id: String, adopted: bool },
        MergeUnconfirmed { id: String },
        RebaseStarted,
        Rebased { pushed: Vec<u64>, current: Vec<u64> },
        RebaseStopped { pushed: Vec<u64>, failed: u64, reason: StackRebaseFailure, untouched: Vec<u64> },
    }
    pub enum PullRequestRejection @tagged {
        StaleHead { head: String },
        ForeignSubject, Invalid, NoCredential, HostDisabled,
        RateLimited { retry_at: u64 },
        NotFound,
        Refused { messages: Vec<String> },
        Failed, Unsupported, StackUnknown, StackChanged,
        LayerChanged { number: u64, expected: String, actual: String },
        LayerNotOpen { number: u64, state: PullRequestState },
        LayerDraft { number: u64 },
        NoPushAccess { numbers: Vec<u64> },
        OperationRunning, MergeRunning, NoGitIdentity, NotLinked,
    }
}

impl PullRequestReactionContent {
    pub const ALL: [Self; 8] = [
        Self::ThumbsUp,
        Self::ThumbsDown,
        Self::Laugh,
        Self::Hooray,
        Self::Confused,
        Self::Heart,
        Self::Rocket,
        Self::Eyes,
    ];
}

impl PullRequestCapabilities {
    pub const ALL: Self = Self::all(true);
    pub const NONE: Self = Self::all(false);

    const fn all(v: bool) -> Self {
        Self {
            reply: v,
            resolve: v,
            reactions: v,
            labels: v,
            request_changes: v,
            draft: v,
            reopen: v,
            auto_merge: v,
            update_branch: v,
            update_merge: v,
            revert: v,
            host_viewed_marks: v,
            merge_message: v,
        }
    }
}

macro_rules! answers {
    ($($method:ident: $variant:ident($answer:ty)),* $(,)?) => {
        impl PullRequestReadResponse {
            $(pub fn $method(self) -> Option<$answer> {
                match self {
                    Self::$variant(answer) => Some(answer),
                    _ => None,
                }
            })*
        }
    };
}
answers!(
    files: Files(PullRequestFiles),
    file_text: FileText(PullRequestFileText),
    conversation: Conversation(Box<PullRequestConversation>),
    thread_replies: ThreadReplies(PullRequestThreadReplies),
    viewed_files: ViewedFiles(PullRequestViewedFiles),
    label_candidates: LabelCandidates(PullRequestLabelCandidates),
    reviewer_candidates: ReviewerCandidates(PullRequestReviewerCandidates),
    action_state: ActionState(PullRequestActionState),
    stack_state: StackState(PullRequestStackActionState),
);

use agent::Attachment;

use super::{Author, MessageOrigin, ThreadRef};
use crate::pull_request::PullRequestKey;

crate::serde_types! {
    pub struct StoredQueuedMessage {
        origin: MessageOrigin,
        ? author: Option<Author>,
        ? space: Option<String>,
        text: String,
        ? relay_transcript: Option<String>,
        ? attachments: Vec<Attachment>,
        ? not_before: Option<u64>,
        ? effort: Option<String>,
        ? sender: Option<ThreadRef>,
        ? sent_at: Option<u64>,
        ? message_id: Option<String>,
        ? due: Option<u64>,
        ? steer_when_running: bool,
        kind: QueuedMessageKind,
        ? unconfirmed: bool,
    }

    pub enum QueuedMessageKind @eq @snake {
        User,
        OrchestrateCallback,
        Continuation,
        PullRequestWake { key: PullRequestKey, id: String },
        ConditionWatchWake { watch_id: String, id: String },
    }
}

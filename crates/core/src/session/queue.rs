use agent::Attachment;

use super::{Author, MessageOrigin, ThreadRef};
use crate::control::Reach;
use crate::pull_request::PullRequestKey;

crate::serde_types! {
    pub struct StoredQueuedMessage {
        origin: MessageOrigin,
        ? author: Option<Author>,
        ? space: Option<String>,
        ? reach: Option<Reach>,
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
        ? delivery_key: Option<String>,
    }

    pub enum QueuedMessageKind @eq @snake {
        User,
        OrchestrateCallback,
        Continuation,
        HandOver { to: agent::DualRole },
        PullRequestWake { key: PullRequestKey, id: String },
    }
}

impl QueuedMessageKind {
    pub fn hands_over(&self) -> bool {
        matches!(self, Self::HandOver { .. })
    }
}

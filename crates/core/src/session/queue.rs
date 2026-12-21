use agent::Attachment;

use super::{Author, MessageOrigin};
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
        ? reports: Vec<QueuedReport>,
        kind: QueuedMessageKind,
        ? unconfirmed: bool,
    }

    pub struct QueuedReport @eq {
        child: String,
        text: String,
        ? remote: Option<RemoteReport>,
    }

    pub struct RemoteReport @eq {
        machine: String,
        report: String,
    }

    pub enum QueuedMessageKind @eq @snake {
        User,
        OrchestrateCallback,
        PullRequestWake { key: PullRequestKey, id: String },
    }
}

use tcode_protocol::{HostMessage, MAX_LINE_BYTES, QueryResponse, encode_line};

pub const RESUBSCRIBE_SINCE: u32 = 48;

#[derive(Clone, Copy, Debug)]
pub struct AttachmentPolicy {
    pub read_budget: Option<u64>,
    pub bulk_stream: bool,
    pub transfers: Option<usize>,
    pub queue: QueuePolicy,
    pub own_interface: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum QueuePolicy {
    Unbounded,
    Bounded {
        max_line_bytes: usize,
        max_queued_bytes: usize,
        max_queued_messages: usize,
        resubscribes: bool,
    },
}

impl AttachmentPolicy {
    pub const LOCAL: Self = Self {
        read_budget: None,
        bulk_stream: false,
        transfers: None,
        queue: QueuePolicy::Unbounded,
        own_interface: true,
    };

    pub fn network() -> Self {
        let empty = HostMessage::QueryResult {
            id: u64::MAX,
            result: Ok(QueryResponse::FileBytes(Vec::new())),
        };
        let envelope = encode_line(&empty).unwrap().len();
        Self {
            read_budget: Some((MAX_LINE_BYTES.saturating_sub(envelope) / 4 * 3) as u64),
            bulk_stream: true,
            transfers: Some(8),
            queue: QueuePolicy::Bounded {
                max_line_bytes: MAX_LINE_BYTES,
                max_queued_bytes: 2 * MAX_LINE_BYTES,
                max_queued_messages: 1024,
                resubscribes: false,
            },
            own_interface: false,
        }
    }

    pub fn own_interface() -> Self {
        Self {
            own_interface: true,
            ..Self::network()
        }
    }

    pub fn for_peer(mut self, protocol_version: u32) -> Self {
        if let QueuePolicy::Bounded { resubscribes, .. } = &mut self.queue {
            *resubscribes = protocol_version >= RESUBSCRIBE_SINCE;
        }
        self
    }

    pub fn line_limit(self) -> Option<usize> {
        match self.queue {
            QueuePolicy::Bounded { max_line_bytes, .. } => Some(max_line_bytes),
            QueuePolicy::Unbounded => None,
        }
    }

    pub fn read_limit(self, requested: Option<u64>) -> Option<u64> {
        match (self.read_budget, requested) {
            (Some(budget), Some(requested)) => Some(budget.min(requested)),
            (budget, requested) => budget.or(requested),
        }
    }
}

pub struct AttachmentMessage {
    pub line: String,
    pub policy: AttachmentPolicy,
}

#[derive(Clone)]
pub struct AttachmentSender {
    sender: async_channel::Sender<AttachmentMessage>,
    policy: AttachmentPolicy,
}

impl AttachmentSender {
    pub fn new(sender: async_channel::Sender<AttachmentMessage>, policy: AttachmentPolicy) -> Self {
        Self { sender, policy }
    }

    pub fn try_send(&self, line: String) -> Result<(), async_channel::TrySendError<String>> {
        self.sender
            .try_send(AttachmentMessage {
                line,
                policy: self.policy,
            })
            .map_err(|error| match error {
                async_channel::TrySendError::Closed(message) => {
                    async_channel::TrySendError::Closed(message.line)
                }
                async_channel::TrySendError::Full(message) => {
                    async_channel::TrySendError::Full(message.line)
                }
            })
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn send_blocking(&self, line: String) -> Result<(), async_channel::SendError<String>> {
        self.sender
            .send_blocking(AttachmentMessage {
                line,
                policy: self.policy,
            })
            .map_err(|error| async_channel::SendError(error.0.line))
    }

    pub fn close(&self) -> bool {
        self.sender.close()
    }

    pub fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }
}

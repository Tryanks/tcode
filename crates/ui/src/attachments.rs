use tcode_core::attachments::AttachError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferLink {
    Local,
    Lan,
    Tunnel,
    Relay,
    /// Remote, but the transport cannot say how (the browser client).
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferVerdict {
    Send,
    /// Over a punched path the user decides; the cost is only their time.
    Confirm,
    /// A relay never carries it: the path is shared with everyone else on
    /// the service and the main stream would stall behind it.
    Reject,
}

pub fn transfer_verdict(link: TransferLink, size: u64, remote_limit: u64) -> TransferVerdict {
    match link {
        TransferLink::Local | TransferLink::Lan => TransferVerdict::Send,
        _ if size <= remote_limit => TransferVerdict::Send,
        TransferLink::Tunnel => TransferVerdict::Confirm,
        TransferLink::Relay | TransferLink::Unknown => TransferVerdict::Reject,
    }
}

pub(crate) fn attach_error_message(error: &AttachError) -> String {
    match error {
        AttachError::UnsupportedType { name } => {
            crate::tr!("attach.unsupported_type", name = name).into_owned()
        }
        AttachError::TooLarge { name } => crate::tr!("attach.too_large", name = name).into_owned(),
    }
}

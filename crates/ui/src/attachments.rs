use tcode_core::attachments::AttachError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferLink {
    Local,
    Lan,
    Tunnel,
    Relay,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferVerdict {
    Send,
    Confirm,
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

pub(crate) fn transfer_rejected_message(
    link: TransferLink,
    name: &str,
    size: u64,
    limit: u64,
) -> String {
    let key = match link {
        TransferLink::Unknown => "attach.link_unknown_rejected",
        _ => "attach.relay_rejected",
    };
    crate::tr_s!(
        key,
        name = name,
        size = crate::thread_export::format_size(size),
        limit = crate::thread_export::format_size(limit)
    )
}

pub(crate) fn attach_error_message(error: &AttachError) -> String {
    match error {
        AttachError::UnsupportedType { name } => {
            crate::tr_s!("attach.unsupported_type", name = name)
        }
        AttachError::TooLarge { name } => crate::tr_s!("attach.too_large", name = name),
    }
}

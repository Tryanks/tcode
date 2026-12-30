use tcode_core::attachments::AttachError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferLink {
    Local,
    Lan,
    Tunnel,
    Relay { unmetered: bool },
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
        TransferLink::Local | TransferLink::Lan | TransferLink::Relay { unmetered: true } => {
            TransferVerdict::Send
        }
        _ if size <= remote_limit => TransferVerdict::Send,
        TransferLink::Tunnel | TransferLink::Relay { unmetered: false } => TransferVerdict::Confirm,
        TransferLink::Unknown => TransferVerdict::Reject,
    }
}

pub fn download_asks(link: TransferLink, size: u64, remote_limit: u64) -> bool {
    link == TransferLink::Relay { unmetered: false } && size > remote_limit
}

pub(crate) fn large_transfer_body(link: TransferLink, name: &str, size: u64) -> String {
    let key = match link {
        TransferLink::Relay { .. } => "attach.relay_body",
        _ => "attach.tunnel_body",
    };
    crate::tr_s!(
        key,
        name = name,
        size = crate::thread_export::format_size(size)
    )
}

pub(crate) fn transfer_rejected_message(name: &str, size: u64, limit: u64) -> String {
    crate::tr_s!(
        "attach.link_unknown_rejected",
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

pub(crate) fn answer_download(
    link: TransferLink,
    question: tcode_client::original::TransferQuestion,
    cx: &mut gpui::App,
) {
    use crate::overlay::{DialogButtons, OverlayExt as _};
    let limit = crate::device::DevicePreferences::remote_attachment_limit_bytes(cx);
    if !download_asks(link, question.len, limit) {
        let _ = question.answer.try_send(true);
        return;
    }
    let Some(window) = cx.active_window() else {
        return;
    };
    let size = crate::thread_export::format_size(question.len);
    let answer = question.answer;
    let _ = window.update(cx, |_, window, cx| {
        window.open_alert_dialog(cx, move |alert, _, _| {
            let answer = answer.clone();
            alert
                .title(crate::tr!("attach.relay_download_title"))
                .description(crate::tr!(
                    "attach.relay_download_body",
                    size = size.clone()
                ))
                .button_props(
                    DialogButtons::default()
                        .ok_text(crate::tr!("attach.relay_download_confirm"))
                        .cancel_text(crate::tr!("mobile.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, _, _| {
                    let _ = answer.try_send(true);
                    true
                })
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_metered_relay_or_an_internet_path_asks_before_a_transfer_over_the_limit() {
        let metered = TransferLink::Relay { unmetered: false };
        let unmetered = TransferLink::Relay { unmetered: true };
        for (link, upload, download) in [
            (TransferLink::Lan, TransferVerdict::Send, false),
            (unmetered, TransferVerdict::Send, false),
            (TransferLink::Tunnel, TransferVerdict::Confirm, false),
            (metered, TransferVerdict::Confirm, true),
        ] {
            assert_eq!(transfer_verdict(link, 3, 2), upload, "{link:?}");
            assert_eq!(download_asks(link, 3, 2), download, "{link:?}");
            assert_eq!(transfer_verdict(link, 2, 2), TransferVerdict::Send);
            assert!(!download_asks(link, 2, 2));
        }
    }
}

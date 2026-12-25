use crate::ui_prelude::*;
use std::borrow::Cow;

use gpui::Div;

use tcode_core::notice::{CallbackEvent, HostNotice, OrchestrateCallback};

use super::super::model::one_line;

const DISCLOSURE_CARD_MAX_HEIGHT: f32 = 320.;

pub(crate) fn notice_label(notice: &HostNotice) -> String {
    match notice {
        HostNotice::Orchestrate(callbacks) => callbacks
            .iter()
            .map(callback_label)
            .collect::<Vec<_>>()
            .join(" · "),
        HostNotice::PullRequest { number, notice } => tr_s!(
            "pull_requests.update_label",
            number = number,
            kinds = crate::pull_requests::watch_notice_kinds(notice)
        ),
        HostNotice::ReportReminder => tr_s!("chat.reminded_report"),
        HostNotice::HandOver { to, .. } => match to {
            agent::DualRole::Lead => tr_s!("chat.work_returned"),
            agent::DualRole::Executor => tr_s!("chat.work_handed_over"),
        },
        HostNotice::Control(messages) => messages
            .iter()
            .map(|message| {
                if let Some(wake) = super::super::model::control_wake(message) {
                    return wake.label();
                }
                match tcode_core::notice::terminal_notice(message) {
                    Some(told) => format!(
                        "{}{}",
                        super::super::tools::terminal::ending_sentence(told.ending),
                        tr_s!(
                            "chat.detail_suffix",
                            detail = one_line(&super::super::tools::terminal::told_detail(&told))
                        )
                    ),
                    None => message.clone(),
                }
            })
            .collect::<Vec<_>>()
            .join(" · "),
    }
}

fn callback_label(callback: &OrchestrateCallback) -> String {
    format!(
        "{} {}",
        one_line(&callback.title),
        callback_kind(&callback.event)
    )
}

pub(crate) fn callback_kind(event: &CallbackEvent) -> Cow<'static, str> {
    match event {
        CallbackEvent::Ended(state) => match state.as_str() {
            "reported" => tr!("chat.callback_card.reported"),
            "updated" => tr!("chat.callback_card.updated"),
            "unreported" => tr!("chat.callback_card.unreported"),
            "failed" => tr!("chat.message_kind.turn_failed"),
            "completed" => tr!("chat.message_kind.turn_finished"),
            other => Cow::Owned(other.to_string()),
        },
        CallbackEvent::Approval => tr!("chat.message_kind.asks_approval"),
        CallbackEvent::Question => tr!("chat.message_kind.asks"),
    }
}

pub(crate) fn disclosure_body(key: &str, full_text: &str, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    crate::material::card(cx)
        .w_full()
        .block_mouse_except_scroll()
        .child(
            div()
                .id(ss!("disclosure-body-{key}"))
                .w_full()
                .max_h(px(DISCLOSURE_CARD_MAX_HEIGHT))
                .overflow_y_scroll_area()
                .child(
                    div()
                        .w_full()
                        .text_body(false, cx)
                        .text_color(muted)
                        .child(full_text.to_string()),
                ),
        )
}

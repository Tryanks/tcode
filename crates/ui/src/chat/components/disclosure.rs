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
        HostNotice::ConditionWatch(notice) => {
            use tcode_core::condition_watch::ConditionWatchOutcome;
            let key = match notice.outcome {
                ConditionWatchOutcome::Matched => "chat.condition_watch_matched",
                ConditionWatchOutcome::Failed => "chat.condition_watch_failed",
                ConditionWatchOutcome::TimedOut => "chat.condition_watch_timed_out",
            };
            tr_s!(key, label = notice.label.as_str())
        }
        HostNotice::ReportReminder => tr_s!("chat.report_reminder"),
        HostNotice::Control(messages) => messages.join(" · "),
    }
}

fn callback_label(callback: &OrchestrateCallback) -> String {
    format!(
        "{} {}",
        one_line(&callback.title),
        callback_event_label(callback)
    )
}

fn callback_event_label(callback: &OrchestrateCallback) -> Cow<'static, str> {
    match &callback.event {
        CallbackEvent::Ended(state) => localized_callback_state(state),
        CallbackEvent::Approval => tr!("chat.orchestrate_state_approval"),
        CallbackEvent::Question => tr!("chat.orchestrate_state_question"),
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

fn localized_callback_state(state: &str) -> Cow<'static, str> {
    match state {
        "completed" => tr!("chat.orchestrate_state_completed"),
        "reported" => tr!("chat.orchestrate_state_reported"),
        "updated" => tr!("chat.orchestrate_state_updated"),
        "unreported" => tr!("chat.orchestrate_state_unreported"),
        "failed" => tr!("chat.orchestrate_state_failed"),
        other => Cow::Owned(other.to_string()),
    }
}

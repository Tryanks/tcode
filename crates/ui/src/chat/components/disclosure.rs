use crate::material::event_card;
use crate::ui_prelude::*;
use std::borrow::Cow;

use gpui::{Div, Role};

use tcode_core::condition_watch::ConditionWatchOutcome;
use tcode_core::notice::{CallbackEvent, HostNotice, OrchestrateCallback};

use super::super::model::one_line;

const DISCLOSURE_CARD_MAX_HEIGHT: f32 = 320.;

pub(crate) fn condition_watch_card(
    key: String,
    title: SharedString,
    outcome: ConditionWatchOutcome,
    received: event_card::Received,
    motion: &crate::motion::owned::Owned,
) -> AnyElement {
    let motion = motion.clone();
    crate::motion::Sampled::new(move |window, cx| {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (glyph, color, status_key) = match outcome {
            ConditionWatchOutcome::Matched => (
                IconName::CircleCheck,
                theme.success,
                "chat.condition_watch_status_matched",
            ),
            ConditionWatchOutcome::Failed => (
                IconName::CircleX,
                theme.danger,
                "chat.condition_watch_status_failed",
            ),
            ConditionWatchOutcome::TimedOut => (
                IconName::TriangleAlert,
                theme.warning,
                "chat.condition_watch_status_timed_out",
            ),
        };
        let status = SharedString::from(tr_s!(status_key));
        let on_toggle = received.on_toggle.clone();
        let header = kids!(
            crate::material::accessible_clickable(
                event_card::header(true, cx),
                ss!("{key}-toggle"),
                Role::Button,
                ss!("{title} · {status}"),
                cx,
            )
            .aria_expanded(received.expanded)
            .cursor_pointer()
            .on_click(move |event, window, cx| on_toggle(event, window, cx)),
            event_card::icon_tile(IconName::Eye, cx),
            event_card::header_text(title, None, cx),
            event_card::status(
                Some(Icon::new(glyph).text_color(color).into_any_element()),
                status,
                color,
                cx,
            ),
            crate::widgets::Chevron::owned_icon(
                &motion,
                ss!("{key}-chevron"),
                received.expanded,
                window,
                cx,
            )
            .text_color(muted)
        );
        let body = received.fold_labelled_in_card(&motion, window, cx);
        kids!(event_card::event_card(cx).dbg(key), header, ..body).into_any_element()
    })
    .into_any_element()
}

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
            let key = match notice.outcome {
                ConditionWatchOutcome::Matched => "chat.condition_watch_matched",
                ConditionWatchOutcome::Failed => "chat.condition_watch_failed",
                ConditionWatchOutcome::TimedOut => "chat.condition_watch_timed_out",
            };
            tr_s!(key, label = notice.label.as_str())
        }
        HostNotice::ReportReminder => tr_s!("chat.reminded_report"),
        HostNotice::Control(messages) => messages
            .iter()
            .map(|message| match super::super::model::control_wake(message) {
                Some(wake) => wake.label(),
                None => message.clone(),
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

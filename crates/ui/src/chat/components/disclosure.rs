use crate::material::event_card::{self, CardTone};
use crate::ui_prelude::*;
use std::borrow::Cow;

use gpui::{ClickEvent, Div, Hsla, Role};

use tcode_core::condition_watch::{ConditionWatchNotice, ConditionWatchOutcome};
use tcode_core::notice::{CallbackEvent, HostNotice, OrchestrateCallback};

use super::super::model::one_line;

const DISCLOSURE_CARD_MAX_HEIGHT: f32 = 320.;

pub(crate) struct FoldCard {
    pub(crate) prefix: &'static str,
    pub(crate) key: String,
    pub(crate) tone: CardTone,
    pub(crate) tile_icon: IconName,
    pub(crate) title: SharedString,
    pub(crate) status_glyph: IconName,
    pub(crate) status_label: SharedString,
    pub(crate) status_color: Hsla,
    pub(crate) message: String,
    pub(crate) expanded: bool,
}

pub(crate) fn fold_card(
    card: FoldCard,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    motion: &crate::motion::owned::Owned,
) -> AnyElement {
    let motion = motion.clone();
    crate::motion::Sampled::new(move |window, cx| {
        let muted = cx.theme().muted_foreground;
        let prefix = card.prefix;
        let key = &card.key;
        let header = kids!(
            crate::material::accessible_clickable(
                event_card::header(true, cx),
                ss!("{prefix}-toggle-{key}"),
                Role::Button,
                ss!("{} · {}", card.title, card.status_label),
                cx,
            )
            .aria_expanded(card.expanded)
            .cursor_pointer()
            .on_click(on_toggle),
            event_card::icon_tile(card.tile_icon, cx),
            event_card::header_text(card.title.clone(), None, cx),
            event_card::status(
                Some(
                    Icon::new(card.status_glyph)
                        .text_color(card.status_color)
                        .into_any_element(),
                ),
                card.status_label.clone(),
                card.status_color,
                cx,
            ),
            crate::widgets::Chevron::owned_icon(
                &motion,
                ss!("{prefix}-chevron-{key}"),
                card.expanded,
                window,
                cx,
            )
            .text_color(muted)
        );
        let message = card.message.clone();
        let body = event_card::fold_section(
            &motion,
            format!("{prefix}-fold-{key}"),
            card.expanded,
            window,
            cx,
            |_, cx| {
                div()
                    .id(ss!("{prefix}-body-{key}"))
                    .w_full()
                    .max_h(px(DISCLOSURE_CARD_MAX_HEIGHT))
                    .overflow_y_scroll_area()
                    .child(
                        div()
                            .w_full()
                            .text_body(false, cx)
                            .text_color(muted)
                            .child(message.clone()),
                    )
            },
        );
        kids!(
            event_card::event_card(card.tone, cx).dbg(card.key.clone()),
            header,
            ..body
        )
        .into_any_element()
    })
    .into_any_element()
}

pub(crate) fn condition_watch_card(
    key: &str,
    title: SharedString,
    notice: &ConditionWatchNotice,
    message: &str,
    expanded: bool,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    motion: &crate::motion::owned::Owned,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let (tone, status_glyph, status_color, status_key) = match notice.outcome {
        ConditionWatchOutcome::Matched => (
            CardTone::Neutral,
            IconName::CircleCheck,
            theme.success,
            "chat.condition_watch_status_matched",
        ),
        ConditionWatchOutcome::Failed => (
            CardTone::Danger,
            IconName::CircleX,
            theme.danger,
            "chat.condition_watch_status_failed",
        ),
        ConditionWatchOutcome::TimedOut => (
            CardTone::Warning,
            IconName::TriangleAlert,
            theme.warning,
            "chat.condition_watch_status_timed_out",
        ),
    };
    fold_card(
        FoldCard {
            prefix: "condition-watch-update",
            key: key.to_owned(),
            tone,
            tile_icon: IconName::Eye,
            title,
            status_glyph,
            status_label: SharedString::from(tr_s!(status_key)),
            status_color,
            message: message.to_owned(),
            expanded,
        },
        on_toggle,
        motion,
    )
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

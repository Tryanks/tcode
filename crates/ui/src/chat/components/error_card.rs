use crate::material::event_card::{self, CardTone};
use crate::ui_prelude::*;
use crate::widgets::clock::Clock;
use crate::widgets::menu::{ContextMenuExt as _, CopyText};
use gpui::ClickEvent;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

fn retry_countdown(left_ms: u64) -> SharedString {
    tr_s!("chat.capacity_retry.countdown", seconds = left_ms / 1000).into()
}

pub(crate) enum LimitResume {
    Retry {
        retry_at: Option<u64>,
        on_retry: ClickHandler,
        on_cancel: ClickHandler,
    },
    Offer {
        on_schedule: ClickHandler,
    },
    Scheduled {
        resets_at: u64,
        on_cancel: ClickHandler,
    },
}

pub(crate) fn error_card(
    id: &str,
    message: &str,
    copied: bool,
    resume: Option<LimitResume>,
    on_copy: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    motion: &crate::motion::owned::Owned,
    cx: &App,
) -> AnyElement {
    let copy = Button::new(ss!("copy-error:{id}"))
        .motion(motion)
        .ghost_xs()
        .icon(if copied {
            IconName::Check
        } else {
            IconName::Copy
        })
        .label(if copied {
            tr!("chat.copied")
        } else {
            tr!("chat.copy")
        })
        .on_click(on_copy);
    let resume_row = resume.map(|resume| match resume {
        LimitResume::Retry {
            retry_at,
            on_retry,
            on_cancel,
        } => h_flex()
            .gap_2()
            .items_center()
            .child(
                Button::new(ss!("retry-turn:{id}"))
                    .motion(motion)
                    .outline()
                    .xsmall()
                    .map(|button| match retry_at {
                        Some(retry_at) => button
                            .aria_label(retry_countdown(
                                retry_at.saturating_sub(crate::time::now_secs(cx)) * 1000,
                            ))
                            .child(Clock::until(
                                ss!("retry-countdown:{id}"),
                                retry_at,
                                retry_countdown,
                            )),
                        None => button.label(tr!("chat.capacity_retry.retry")),
                    })
                    .on_click(on_retry),
            )
            .when(retry_at.is_some(), |row| {
                row.child(
                    Button::new(ss!("cancel-retry:{id}"))
                        .motion(motion)
                        .ghost_xs()
                        .label(tr!("chat.limit_resume.cancel"))
                        .on_click(on_cancel),
                )
            })
            .into_any_element(),
        LimitResume::Offer { on_schedule } => h_flex()
            .gap_2()
            .items_center()
            .child(
                Button::new(ss!("schedule-limit-resume:{id}"))
                    .motion(motion)
                    .outline()
                    .xsmall()
                    .icon(IconName::ArrowUp)
                    .label(tr!("chat.limit_resume.schedule"))
                    .on_click(on_schedule),
            )
            .into_any_element(),
        LimitResume::Scheduled {
            resets_at,
            on_cancel,
        } => h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .child(
                div()
                    .text_secondary(false, cx)
                    .text_color(cx.theme().danger_foreground)
                    .child(Clock::until(
                        ss!("limit-resume-countdown:{id}"),
                        resets_at,
                        |left| {
                            tr_s!(
                                "chat.limit_resume.resumes_in",
                                countdown = crate::time::format_countdown(left / 1000)
                            )
                            .into()
                        },
                    )),
            )
            .spacer()
            .child(
                Button::new(ss!("cancel-limit-resume:{id}"))
                    .motion(motion)
                    .ghost_xs()
                    .icon(IconName::Close)
                    .label(tr!("chat.limit_resume.cancel"))
                    .on_click(on_cancel),
            )
            .into_any_element(),
    });
    let theme = cx.theme();
    let header = event_card::header(true, cx)
        .child(event_card::tinted_tile(
            IconName::TriangleAlert,
            theme.danger_foreground,
            cx,
        ))
        .child(event_card::header_text(tr_s!("chat.error_label"), None, cx))
        .child(copy);
    let id_selector = id.to_owned();
    event_card::event_card(CardTone::Danger, cx)
        .debug_selector(move || format!("error-card-{id_selector}"))
        .child(header)
        .child(
            event_card::section(cx).child(
                div()
                    .w_full()
                    .text_body(false, cx)
                    .text_color(theme.danger_foreground)
                    .whitespace_normal()
                    .child(message.to_string()),
            ),
        )
        .when_some(resume_row, |card, row| {
            card.child(event_card::footer(cx).child(row))
        })
        .context_menu({
            let message = message.to_string();
            move |menu, _, _| menu.menu(tr_s!("chat.copy_error"), CopyText(message.clone()))
        })
        .into_any_element()
}

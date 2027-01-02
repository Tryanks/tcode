use crate::material::{StatusTone, event_card};
use crate::scene::Activation;
use crate::ui_prelude::*;
use crate::widgets::clock::Clock;
use crate::widgets::menu::{ContextMenuExt as _, CopyText};

type ClickHandler = Box<dyn Fn(&Activation, &mut Surface, &mut ClientUi)>;

fn retry_countdown(left_ms: u64) -> SmolStr {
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
    on_copy: impl Fn(&Activation, &mut Surface, &mut ClientUi) + 'static,
    motion: &crate::motion::owned::Owned,
    cx: &ClientUi,
) -> Widget {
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
        .on_activate(on_copy);
    let resume_row = resume.map(|resume| match resume {
        LimitResume::Retry {
            retry_at,
            on_retry,
            on_cancel,
        } => kids!(hstack()
            .gap(8.0)
            .items_center(), Button::new(ss!("retry-turn:{id}"))
                    .motion(motion)
                    .outline_xs()
                    .map_view(|button| match retry_at {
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
                    .on_activate(on_retry), if retry_at.is_some() => Button::new(ss!("cancel-retry:{id}"))
                        .motion(motion)
                        .ghost_xs()
                        .label(tr!("chat.limit_resume.cancel"))
                        .on_activate(on_cancel))
            .widget(),
        LimitResume::Offer { on_schedule } => hstack()
            .gap(8.0)
            .items_center()
            .child(
                Button::new(ss!("schedule-limit-resume:{id}"))
                    .motion(motion)
                    .outline_xs()
                    .icon(IconName::ArrowUp)
                    .label(tr!("chat.limit_resume.schedule"))
                    .on_activate(on_schedule),
            )
            .widget(),
        LimitResume::Scheduled {
            resets_at,
            on_cancel,
        } => hstack()
            .fill_width()
            .gap(8.0)
            .items_center()
            .child(
                block()
                    .text_secondary(false, cx)
                    .ink(cx.theme().danger_foreground)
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
                    .on_activate(on_cancel),
            )
            .widget(),
    });
    let theme = cx.theme();
    let header = kids!(
        event_card::header(true, cx),
        event_card::tinted_tile(IconName::TriangleAlert, StatusTone::Danger, cx),
        event_card::header_text(tr_s!("chat.error_label"), None, cx),
        copy
    );
    let id_selector = id.to_owned();
    kids!(
        event_card::event_card(cx).dbg(format!("error-card-{id_selector}")),
        header,
        event_card::section(cx).child(
            block()
                .fill_width()
                .text_body(false, cx)
                .ink(theme.danger_foreground)
                .whitespace_normal()
                .child(message.to_string()),
        )
    )
    .when_some(resume_row, |card, row| {
        card.child(event_card::footer(cx).child(row))
    })
    .context_menu({
        let message = message.to_string();
        move |menu, _, _| menu.menu(tr_s!("chat.copy_error"), CopyText(message.clone()))
    })
    .widget()
}

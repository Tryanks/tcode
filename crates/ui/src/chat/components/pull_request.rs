use crate::material::event_card;
use crate::scene::Decorate as _;
use crate::ui_prelude::*;
use fuju::Role;
use tcode_core::pull_request_watch::{WatchChangeKind, WatchNotice};

use super::changed_files::ClickHandler;

const RECORD_LINE: f32 = 12.5;
const RECORD_TIME: f32 = 11.5;
const RECORD_GLYPH: f32 = 15.;
const RECORD_INSET: f32 = 12.;

pub(crate) struct PullRequestRecord {
    pub(crate) said: SmolStr,
    pub(crate) at: Option<SmolStr>,
    pub(crate) title: SmolStr,
    pub(crate) place: SmolStr,
    pub(crate) branches: Option<(SmolStr, SmolStr)>,
    pub(crate) on_open: Option<ClickHandler>,
}

pub(crate) fn record_card(id: &str, record: PullRequestRecord, cx: &ClientUi) -> Widget {
    let theme = cx.theme();
    let typography = &theme.tokens.typography;
    let event = kids!(
        hstack().full_min().items_center().gap(7.),
        Icon::new(IconName::GitPullRequest)
            .size(RECORD_GLYPH)
            .ink(theme.muted_foreground),
        block().min_width(0.0).child(fade_text(record.said)),
        ..record.at.map(|at| {
            block()
                .fixed()
                .margin_left(crate::scene::Length::Auto)
                .font_family(typography.mono.clone())
                .text_size(RECORD_TIME)
                .child(at)
        })
    );
    let title = block()
        .full_min()
        .margin_top(4.)
        .margin_bottom(1.)
        .text_token(&typography.sm)
        .font_medium()
        .ink(theme.foreground)
        .child(record.title);
    let meta = hstack()
        .full_min()
        .flex_wrap()
        .items_center()
        .gap(4.)
        .text_token(&typography.xs)
        .child(record.place)
        .when_some(record.branches, |meta, (head, base)| {
            kids!(
                meta,
                "·",
                block()
                    .min_width(0.0)
                    .font_family(typography.mono.clone())
                    .child(ss!("{head} → {base}"))
            )
        });
    let link = record.on_open.map(|on_open| {
        let selector = format!("pull-request-record-open-{id}");
        let label = SmolStr::from(tr_s!("pull_requests.record_open"));
        crate::material::accessible_clickable(
            block(),
            SmolStr::from(selector.clone()),
            Role::Link,
            label.clone(),
            cx,
        )
        .margin_top(7.)
        .pointer()
        .ink(theme.primary)
        .on_activate(move |event, window, cx| on_open(event, window, cx))
        .dbg(selector)
        .child(ss!("{label} ›"))
    });
    let selector = format!("pull-request-record-{id}");
    kids!(
        vstack()
            .full_min()
            .pad_y(2.)
            .pad_left(RECORD_INSET)
            .border_left(2.)
            .border_color(theme.border)
            .text_token(&typography.xs)
            .text_size(RECORD_LINE)
            .ink(theme.muted_foreground)
            .dbg(selector),
        event,
        title,
        meta,
        ..link
    )
    .widget()
}

fn chip(notice: &WatchNotice, label: SmolStr, cx: &ClientUi) -> crate::scene::Block {
    use crate::material::{StatusTone, marked_status_chip, quiet_status_chip, status_chip};
    if matches!(notice, WatchNotice::Merged) {
        return marked_status_chip(cx.theme().merged, label, cx);
    }
    let tone = match notice {
        WatchNotice::Update { kinds, .. } => {
            let has = |kind| kinds.contains(&kind);
            if has(WatchChangeKind::ChecksFailed) || has(WatchChangeKind::MergeConflict) {
                Some(StatusTone::Warning)
            } else if has(WatchChangeKind::ChecksPassed) {
                Some(StatusTone::Success)
            } else {
                None
            }
        }
        WatchNotice::Merged => None,
        WatchNotice::Closed => None,
        WatchNotice::Unreadable => Some(StatusTone::Warning),
    };
    match tone {
        Some(tone) => status_chip(tone, label, cx),
        None => quiet_status_chip(label, cx),
    }
}

pub(crate) struct Update {
    pub(crate) key: String,
    pub(crate) title: SmolStr,
    pub(crate) line: Option<SmolStr>,
    pub(crate) at: Option<SmolStr>,
    pub(crate) received: event_card::Received,
}

pub(crate) fn update_card(
    update: Update,
    notice: &WatchNotice,
    motion: &crate::motion::owned::Owned,
) -> Widget {
    let kinds = SmolStr::from(crate::pull_requests::watch_notice_kinds(notice));
    let notice = notice.clone();
    let motion = motion.clone();
    crate::motion::Sampled::new(move |window, cx| {
        let Update {
            key,
            title,
            line,
            at,
            received,
        } = update;
        let muted = cx.theme().muted_foreground;
        let on_toggle = received.on_toggle.clone();
        let text = kids!(
            vstack().grow_clip(),
            block()
                .min_width(0.0)
                .text_token(&cx.theme().tokens.typography.sm)
                .font_medium()
                .ink(cx.theme().foreground)
                .child(fade_text(title.clone())),
            ..line.map(|line| {
                block()
                    .min_width(0.0)
                    .text_xs_tok(cx)
                    .ink(muted)
                    .dbg(format!("pull-request-update-line-{key}"))
                    .child(fade_text(line))
            })
        );
        let header = kids!(
            crate::material::accessible_clickable(
                event_card::header(false, cx),
                ss!("pull-request-update-toggle-{key}"),
                Role::Button,
                ss!("{title} · {kinds}"),
                cx,
            )
            .aria_expanded(received.expanded)
            .pointer()
            .on_activate(move |event, window, cx| on_toggle(event, window, cx)),
            event_card::icon_tile(IconName::GitPullRequest, cx),
            text,
            ..at.map(|at| block().fixed().text_xs_tok(cx).ink(muted).child(at)),
            chip(&notice, kinds.clone(), cx)
                .fixed()
                .dbg(format!("pull-request-update-chip-{key}")),
            crate::widgets::Chevron::owned_icon(
                &motion,
                ss!("pull-request-update-chevron-{key}"),
                received.expanded,
                window,
                cx,
            )
            .ink(muted)
        );
        let body = received.fold_labelled_in_card(&motion, window, cx);
        kids!(event_card::event_card(cx).dbg(key), header, ..body).widget()
    })
    .widget()
}

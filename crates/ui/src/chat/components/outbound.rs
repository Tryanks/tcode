use crate::ui_prelude::*;

use crate::material::{StatusTone, event_card};
use gpui::{Div, Role};

use super::notices::{ACTOR, thread_title, with_machine};

pub(crate) struct Title {
    pub(crate) key: String,
    pub(crate) title: SharedString,
    pub(crate) machine: Option<String>,
    pub(crate) on_open: Option<event_card::Toggle>,
}

pub(crate) struct Phrase {
    pub(crate) text: SharedString,
    pub(crate) tone: Option<StatusTone>,
}

pub(crate) struct TargetLine {
    pub(crate) title: Title,
    pub(crate) phrase: Option<Phrase>,
}

pub(crate) struct Expanded {
    pub(crate) body: Option<AnyElement>,
    pub(crate) attachments: Option<AnyElement>,
    pub(crate) targets: Vec<TargetLine>,
    pub(crate) rows: Vec<AnyElement>,
}

pub(crate) struct OutboundRow {
    pub(crate) key: String,
    pub(crate) icon: IconName,
    pub(crate) tone: Option<StatusTone>,
    pub(crate) sentence: String,
    pub(crate) titles: Vec<Title>,
    pub(crate) phrase: Option<Phrase>,
    pub(crate) text: Option<SharedString>,
    pub(crate) at: Option<SharedString>,
    pub(crate) expanded: bool,
    pub(crate) on_toggle: Option<event_card::Toggle>,
    pub(crate) detail: Option<Expanded>,
    pub(crate) received: Option<event_card::Received>,
}

fn title_link(title: Title, cx: &App) -> (AnyElement, Option<String>) {
    let Title {
        key,
        title,
        machine,
        on_open,
    } = title;
    let on_open = on_open.map(|on_open| {
        Box::new(
            move |event: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                on_open(event, window, cx)
            },
        ) as super::changed_files::ClickHandler
    });
    (
        thread_title(key, title, on_open, cx).into_any_element(),
        machine,
    )
}

fn phrase_element(phrase: Phrase, key: &str, cx: &App) -> Div {
    let tint = phrase
        .tone
        .map_or(cx.theme().muted_foreground, |tone| tone.foreground(cx));
    div()
        .min_w_0()
        .flex_shrink_1()
        .text_color(tint)
        .dbg(format!("outbound-phrase-{key}"))
        .child(fade_text(phrase.text))
}

fn sentence_line(
    key: &str,
    sentence: &str,
    titles: Vec<Title>,
    phrase: Option<Phrase>,
    cx: &App,
) -> Div {
    let (before, after) = sentence.split_once(ACTOR).unwrap_or((sentence, ""));
    let separator = tr_s!("list.separator");
    let mut line = h_flex()
        .min_w_0()
        .flex_shrink_1()
        .gap_1()
        .items_center()
        .child_if(!before.trim().is_empty(), || {
            div().flex_none().child(before.trim().to_owned())
        });
    let count = titles.len();
    for (index, title) in titles.into_iter().enumerate() {
        let (link, machine) = title_link(title, cx);
        line = with_machine(line, link, machine, cx);
        if index + 1 < count {
            line = line.child(div().flex_none().child(separator.trim().to_owned()));
        }
    }
    let after = after.trim().to_owned();
    line.child_if(!after.is_empty(), || {
        div().min_w_0().flex_shrink_1().child(fade_text(after))
    })
    .when_some(phrase, |line, phrase| {
        line.child(div().flex_none().child("·"))
            .child(phrase_element(phrase, key, cx))
    })
}

fn target_line(key: &str, index: usize, target: TargetLine, cx: &App) -> Div {
    let (link, machine) = title_link(target.title, cx);
    let row = with_machine(
        h_flex()
            .min_w_0()
            .gap_1()
            .items_center()
            .dbg(format!("outbound-target-{key}-{index}")),
        link,
        machine,
        cx,
    );
    row.when_some(target.phrase, |row, phrase| {
        row.child(div().flex_none().child("·"))
            .child(phrase_element(phrase, &format!("{key}-{index}"), cx))
    })
}

pub(crate) fn outbound_row(row: OutboundRow, motion: &crate::motion::owned::Owned) -> AnyElement {
    let motion = motion.clone();
    crate::motion::Sampled::new(move |window, cx| {
        let OutboundRow {
            key,
            icon,
            tone,
            sentence,
            titles,
            phrase,
            text,
            at,
            expanded,
            on_toggle,
            detail,
            received,
        } = row;
        let muted = cx.theme().muted_foreground;
        let tint = tone.map_or(muted, |tone| tone.foreground(cx));
        let chevron = on_toggle.is_some().then(|| {
            crate::widgets::Chevron::owned_icon(
                &motion,
                ss!("outbound-{key}-chevron"),
                expanded,
                window,
                cx,
            )
            .flex_none()
            .size(px(13.))
        });
        let first = kids!(
            h_flex()
                .full_min()
                .gap_1p5()
                .items_center()
                .text_xs_tok(cx)
                .text_color(muted),
            Icon::new(icon).flex_none().size(px(13.)).text_color(tint),
            sentence_line(&key, &sentence, titles, phrase, cx),
            ..chevron,
            div().flex_1(),
            ..at.map(|at| div().flex_none().child(at))
        );
        let second = text.filter(|_| !expanded).map(|text| {
            div()
                .w_full()
                .min_w_0()
                .pl(px(13. + 6.))
                .text_body(false, cx)
                .text_color(cx.theme().foreground)
                .dbg(format!("outbound-text-{key}"))
                .child(fade_text(text))
        });
        let head = kids!(v_flex().w_full().gap(px(2.)), first, ..second);
        let head = match on_toggle {
            Some(on_toggle) => crate::material::accessible_clickable(
                head,
                ss!("outbound-{key}"),
                Role::Button,
                SharedString::from(sentence.replace(ACTOR, "")),
                cx,
            )
            .aria_expanded(expanded)
            .dbg(format!("outbound-{key}"))
            .cursor_pointer()
            .on_click(move |event, window, cx| on_toggle(event, window, cx))
            .into_any_element(),
            None => head.id_dbg(ss!("outbound-{key}")).into_any_element(),
        };
        let fold_key = key.clone();
        let inner = motion.clone();
        let more =
            motion.fold_if(
                format!("outbound-{key}-detail"),
                expanded && detail.is_some(),
                window,
                cx,
                move |window, cx| {
                    let Expanded {
                        body,
                        attachments,
                        targets,
                        rows,
                    } = detail.expect("an expanded outbound row has its detail");
                    let toggle = received
                        .as_ref()
                        .map(|received| received.toggle(&inner, window, cx));
                    let fold = received
                        .as_ref()
                        .and_then(|received| received.fold_framed(None, &inner, window, cx));
                    kids!(
                        v_flex()
                            .w_full()
                            .pl(px(13. + 6.))
                            .pt_1()
                            .gap_2()
                            .dbg(format!("outbound-detail-{fold_key}")),
                        ..body.map(|body| div()
                            .w_full()
                            .text_body(false, cx)
                            .text_color(cx.theme().foreground)
                            .child(body)),
                        ..attachments,
                        ..(!targets.is_empty()).then(|| {
                            v_flex()
                                .w_full()
                                .gap_1()
                                .text_xs_tok(cx)
                                .text_color(cx.theme().muted_foreground)
                                .children(targets.into_iter().enumerate().map(|(index, target)| {
                                    target_line(&fold_key, index, target, cx)
                                }))
                        }),
                        ..(!rows.is_empty()).then(|| v_flex().w_full().gap_2().children(rows)),
                        ..toggle,
                        ..fold
                    )
                },
            );
        kids!(v_flex().w_full(), head, ..more).into_any_element()
    })
    .into_any_element()
}

use crate::ui_prelude::*;

use crate::material::{StatusTone, event_card};
use crate::scene::Block;
use fuju::Role;

use super::notices::{ACTOR, thread_title, with_machine};

pub(crate) struct Title {
    pub(crate) key: String,
    pub(crate) title: SmolStr,
    pub(crate) machine: Option<String>,
    pub(crate) on_open: Option<event_card::Toggle>,
}

pub(crate) struct Phrase {
    pub(crate) text: SmolStr,
    pub(crate) tone: Option<StatusTone>,
}

pub(crate) struct TargetLine {
    pub(crate) title: Title,
    pub(crate) phrase: Option<Phrase>,
}

pub(crate) struct Expanded {
    pub(crate) body: Option<Widget>,
    pub(crate) attachments: Option<Widget>,
    pub(crate) targets: Vec<TargetLine>,
    pub(crate) rows: Vec<Widget>,
}

pub(crate) struct OutboundRow {
    pub(crate) key: String,
    pub(crate) icon: IconName,
    pub(crate) tone: Option<StatusTone>,
    pub(crate) sentence: String,
    pub(crate) titles: Vec<Title>,
    pub(crate) phrase: Option<Phrase>,
    pub(crate) text: Option<SmolStr>,
    pub(crate) at: Option<SmolStr>,
    pub(crate) expanded: bool,
    pub(crate) on_toggle: Option<event_card::Toggle>,
    pub(crate) detail: Option<Expanded>,
    pub(crate) received: Option<event_card::Received>,
}

fn title_link(title: Title, cx: &ClientUi) -> (Widget, Option<String>) {
    let Title {
        key,
        title,
        machine,
        on_open,
    } = title;
    let on_open = on_open.map(|on_open| {
        Box::new(
            move |event: &crate::scene::Activation, window: &mut Surface, cx: &mut ClientUi| {
                on_open(event, window, cx)
            },
        ) as super::changed_files::ClickHandler
    });
    (thread_title(key, title, on_open, cx).widget(), machine)
}

fn phrase_element(phrase: Phrase, key: &str, cx: &ClientUi) -> Block {
    let tint = phrase
        .tone
        .map_or(cx.theme().muted_foreground, |tone| tone.foreground(cx));
    block()
        .min_width(0.0)
        .flex_shrink(1.)
        .ink(tint)
        .dbg(format!("outbound-phrase-{key}"))
        .child(fade_text(phrase.text))
}

fn sentence_line(
    key: &str,
    sentence: &str,
    titles: Vec<Title>,
    phrase: Option<Phrase>,
    cx: &ClientUi,
) -> Block {
    let (before, after) = sentence.split_once(ACTOR).unwrap_or((sentence, ""));
    let separator = tr_s!("list.separator");
    let mut line = hstack()
        .min_width(0.0)
        .flex_shrink(1.)
        .gap(4.0)
        .items_center()
        .child_if(!before.trim().is_empty(), || {
            block().fixed().child(before.trim().to_owned())
        });
    let count = titles.len();
    for (index, title) in titles.into_iter().enumerate() {
        let (link, machine) = title_link(title, cx);
        line = with_machine(line, link, machine, cx);
        if index + 1 < count {
            line = line.child(block().fixed().child(separator.trim().to_owned()));
        }
    }
    let after = after.trim().to_owned();
    line.child_if(!after.is_empty(), || {
        block()
            .min_width(0.0)
            .flex_shrink(1.)
            .child(fade_text(after))
    })
    .when_some(phrase, |line, phrase| {
        line.child(block().fixed().child("·"))
            .child(phrase_element(phrase, key, cx))
    })
}

fn target_line(key: &str, index: usize, target: TargetLine, cx: &ClientUi) -> Block {
    let (link, machine) = title_link(target.title, cx);
    let row = with_machine(
        hstack()
            .min_width(0.0)
            .gap(4.0)
            .items_center()
            .dbg(format!("outbound-target-{key}-{index}")),
        link,
        machine,
        cx,
    );
    row.when_some(target.phrase, |row, phrase| {
        row.child(block().fixed().child("·")).child(phrase_element(
            phrase,
            &format!("{key}-{index}"),
            cx,
        ))
    })
}

pub(crate) fn outbound_row(row: OutboundRow, motion: &crate::motion::owned::Owned) -> Widget {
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
            .fixed()
            .size(13.)
        });
        let first = kids!(
            hstack()
                .full_min()
                .gap(6.0)
                .items_center()
                .text_xs_tok(cx)
                .ink(muted),
            Icon::new(icon).fixed().size(13.).ink(tint),
            sentence_line(&key, &sentence, titles, phrase, cx),
            ..chevron,
            block().grow(),
            ..at.map(|at| block().fixed().child(at))
        );
        let second = text.filter(|_| !expanded).map(|text| {
            block()
                .fill_width()
                .min_width(0.0)
                .pad_left(13. + 6.)
                .text_body(false, cx)
                .ink(cx.theme().foreground)
                .dbg(format!("outbound-text-{key}"))
                .child(fade_text(text))
        });
        let head = kids!(vstack().fill_width().gap(2.), first, ..second);
        let head = match on_toggle {
            Some(on_toggle) => crate::material::accessible_clickable(
                head,
                ss!("outbound-{key}"),
                Role::Button,
                SmolStr::from(sentence.replace(ACTOR, "")),
                cx,
            )
            .aria_expanded(expanded)
            .dbg(format!("outbound-{key}"))
            .pointer()
            .on_activate(move |event, window, cx| on_toggle(event, window, cx))
            .widget(),
            None => head.id_dbg(ss!("outbound-{key}")).widget(),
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
                        vstack()
                            .fill_width()
                            .pad_left(13. + 6.)
                            .pad_top(4.0)
                            .gap(8.0)
                            .dbg(format!("outbound-detail-{fold_key}")),
                        ..body.map(|body| block()
                            .fill_width()
                            .text_body(false, cx)
                            .ink(cx.theme().foreground)
                            .child(body)),
                        ..attachments,
                        ..(!targets.is_empty()).then(|| {
                            vstack()
                                .fill_width()
                                .gap(4.0)
                                .text_xs_tok(cx)
                                .ink(cx.theme().muted_foreground)
                                .children(targets.into_iter().enumerate().map(|(index, target)| {
                                    target_line(&fold_key, index, target, cx)
                                }))
                        }),
                        ..(!rows.is_empty()).then(|| vstack().fill_width().gap(8.0).children(rows)),
                        ..toggle,
                        ..fold
                    )
                },
            );
        kids!(vstack().fill_width(), head, ..more).widget()
    })
    .widget()
}

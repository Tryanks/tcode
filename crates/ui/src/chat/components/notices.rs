use crate::ui_prelude::*;

use crate::chat::model::one_line;
use crate::scene::Decorate as _;
use crate::scene::{Activation, Block};
use fuju::Role;

use super::changed_files::ClickHandler;

crate::tr_scope!("chat.");

const BODY_MAX_HEIGHT: f32 = 320.;

pub(crate) struct Capsule {
    pub(crate) glyph: Option<Icon>,
    pub(crate) label: String,
    pub(crate) role: Option<String>,
    pub(crate) back: Option<(String, ClickHandler)>,
}

fn capsule(id: SmolStr, capsule: Capsule, warning: bool, cx: &ClientUi) -> Widget {
    let theme = cx.theme();
    let spacing = &theme.tokens.spacing;
    let (fill, hover) = (
        theme.foreground.opacity(0.06),
        theme.foreground.opacity(0.11),
    );
    let tint = if warning {
        theme.warning_foreground
    } else {
        theme.foreground
    };
    let Capsule {
        glyph,
        label,
        role,
        back,
    } = capsule;
    let content = |pill: Block| {
        kids!(
            pill.min_width(0.0)
                .items_center()
                .gap(spacing.xs + 2.)
                .pad_x(spacing.sm + 5.)
                .pad_y(3.)
                .pill()
                .background(fill)
                .ink(theme.foreground)
                .font_medium(),
            ..glyph.map(|glyph| glyph.fixed()),
            fade_box(label),
            ..role.map(|role| {
                block()
                    .fixed()
                    .font_normal()
                    .ink(theme.muted_foreground)
                    .child(role)
            })
        )
    };
    match back {
        None => content(hstack()).widget(),
        Some((name, on_press)) => {
            let tooltip = name.clone();
            crate::material::accessible_clickable(
                content(hstack()).child(Icon::new(IconName::Undo2).size(13.).fixed().ink(tint)),
                id.clone(),
                Role::Button,
                name,
                cx,
            )
            .dbg(id.to_string())
            .pointer()
            .hover(move |pill| pill.background(hover))
            .on_activate(move |event, window, cx| on_press(event, window, cx))
            .with_text_tooltip(tooltip)
            .widget()
        }
    }
}

pub(crate) fn capsule_row(
    id: SmolStr,
    from: Option<Capsule>,
    to: Capsule,
    warning: bool,
    trailing: Option<Widget>,
    cx: &ClientUi,
) -> Block {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let from_id = ss!("{id}-from");
    let to_id = ss!("{id}-to");
    kids!(
        hstack()
            .id_dbg(id.clone())
            .fill_width()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(8.0)
            .text_token(&theme.tokens.typography.xs)
            .ink(muted)
            .when_some(from, |row, from| {
                kids!(
                    row,
                    capsule(from_id, from, warning, cx),
                    Icon::new(IconName::ArrowRight).size(15.).ink(muted)
                )
            }),
        capsule(to_id, to, warning, cx),
        ..trailing
    )
}

pub(crate) fn capsule_note(id: SmolStr, text: String, tint: fuju::Color, cx: &ClientUi) -> Block {
    hstack()
        .id(id.clone())
        .dbg(id)
        .fill_width()
        .justify_center()
        .text_xs_tok(cx)
        .ink(tint)
        .child(block().min_width(0.0).text_center().child(text))
}

pub(crate) struct Actor {
    pub(crate) title: SmolStr,
    pub(crate) machine: Option<String>,
    pub(crate) on_open: Option<ClickHandler>,
}

pub(crate) fn thread_title(
    id: String,
    title: SmolStr,
    on_open: Option<ClickHandler>,
    cx: &ClientUi,
) -> impl crate::scene::IntoWidget {
    crate::material::accessible_clickable(
        block(),
        SmolStr::from(id.clone()),
        Role::Link,
        title.clone(),
        cx,
    )
    .dbg(id)
    .min_width(0.0)
    .flex_shrink(1.)
    .clip()
    .font_medium()
    .ink(cx.theme().foreground)
    .child(fade_text(title))
    .when_some(on_open, |link, on_open| {
        link.pointer()
            .hover(|link| link.underline())
            .on_activate(move |event, window, cx| {
                cx.stop_propagation();
                on_open(event, window, cx)
            })
            .with_text_tooltip(tr!("tools.open_thread"))
    })
}

pub(crate) fn with_machine(
    row: crate::scene::Block,
    link: impl crate::scene::IntoWidget,
    machine: Option<String>,
    cx: &ClientUi,
) -> crate::scene::Block {
    kids!(
        row,
        link,
        ..machine.map(|machine| crate::material::chip(machine, cx).fixed())
    )
}

pub(crate) const ACTOR: &str = "\u{1}";

pub(crate) struct Activity {
    pub(crate) key: String,
    pub(crate) icon: IconName,
    pub(crate) tone: Option<crate::material::StatusTone>,
    pub(crate) actor: Option<Actor>,
    pub(crate) sentence: String,
    pub(crate) detail: Option<String>,
    pub(crate) at: Option<SmolStr>,
    pub(crate) open: Option<ClickHandler>,
    pub(crate) received: Option<crate::material::event_card::Received>,
}

pub(crate) fn activity_line(activity: Activity, motion: &crate::motion::owned::Owned) -> Widget {
    let motion = motion.clone();
    crate::motion::Sampled::new(move |window, cx| {
        let Activity {
            key,
            icon,
            tone,
            actor,
            sentence,
            detail,
            at,
            open,
            received,
        } = activity;
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let tint = tone.map_or(muted, |tone| tone.foreground(cx));
        let detail = detail.filter(|detail| !detail.trim().is_empty());
        let (before, after) = sentence.split_once(ACTOR).unwrap_or(("", &sentence));
        let mut said = hstack()
            .min_width(0.0)
            .flex_shrink(1.)
            .flex_wrap()
            .gap_x(4.0)
            .items_center()
            .child_if(!before.trim().is_empty(), || {
                block().fixed().child(before.trim().to_owned())
            });
        if let Some(Actor {
            title,
            machine,
            on_open,
        }) = actor
        {
            let link = thread_title(format!("activity-actor-{key}"), title, on_open, cx);
            said = with_machine(said, link, machine, cx);
        }
        let suffix = detail
            .as_deref()
            .map(|detail| tr_s!("chat.detail_suffix", detail = one_line(detail)));
        let after = format!("{}{}", after.trim(), suffix.as_deref().unwrap_or_default());
        let said = said.child_if(!after.is_empty(), || {
            block()
                .min_width(0.0)
                .flex_shrink(1.)
                .when(tone.is_some(), |text| text.ink(tint))
                .when(suffix.is_some(), |text| {
                    text.dbg(format!("activity-detail-{key}"))
                })
                .child(after)
        });
        let chevron = received.as_ref().map(|received| {
            let chevron = crate::widgets::Chevron::owned_icon(
                &motion,
                ss!("{key}-chevron"),
                received.expanded,
                window,
                cx,
            );
            line_mark(chevron.size(13.), cx)
        });
        let open = open.map(|on_open| {
            let label = SmolStr::from(tr_s!("agents.open_child"));
            crate::material::accessible_clickable(
                block(),
                ss!("activity-open-{key}"),
                Role::Link,
                label.clone(),
                cx,
            )
            .dbg(format!("activity-open-{key}"))
            .fixed()
            .pointer()
            .hover(|link| link.underline())
            .on_activate(move |event, window, cx| {
                cx.stop_propagation();
                on_open(event, window, cx)
            })
            .child(label)
        });
        let line = kids!(
            hstack()
                .id_dbg(ss!("activity-{key}"))
                .full_min()
                .gap(6.0)
                .items_start()
                .text_xs_tok(cx)
                .ink(muted),
            line_mark(Icon::new(icon).size(13.).ink(tint), cx),
            said,
            ..chevron,
            block().grow(),
            ..open,
            ..at.map(|at| block().fixed().child(at))
        );
        let line = match &received {
            Some(received) => {
                let on_toggle = received.on_toggle.clone();
                line.aria_expanded(received.expanded)
                    .pointer()
                    .on_activate(move |event, window, cx| on_toggle(event, window, cx))
                    .widget()
            }
            None => line.widget(),
        };
        let fold = received
            .as_ref()
            .and_then(|received| received.fold_below(&motion, window, cx));
        kids!(vstack().fill_width(), line, ..fold).widget()
    })
    .widget()
}

pub(crate) struct ModelChange {
    pub(crate) from: Option<Capsule>,
    pub(crate) to: Capsule,
    pub(crate) rerouted: Option<String>,
}

pub(crate) fn model_change(id: &str, change: ModelChange, cx: &ClientUi) -> Widget {
    let ModelChange { from, to, rerouted } = change;
    let muted = cx.theme().muted_foreground;
    vstack()
        .fill_width()
        .gap(4.0)
        .child(capsule_row(
            ss!("model-change-{id}"),
            from,
            to,
            rerouted.is_some(),
            None,
            cx,
        ))
        .when_some(rerouted, |column, note| {
            column.child(capsule_note(
                ss!("model-change-reason-{id}"),
                note,
                muted,
                cx,
            ))
        })
        .widget()
}

pub(crate) struct Relay {
    pub(crate) from: Option<Capsule>,
    pub(crate) to: Capsule,
    pub(crate) lines: Vec<RelayLine>,
    pub(crate) brief: Option<super::callback_card::Brief>,
    pub(crate) received: Option<crate::material::event_card::Received>,
    pub(crate) rest: Option<Widget>,
}

pub(crate) struct RelayLine {
    pub(crate) text: String,
    pub(crate) warning: bool,
}

pub(crate) fn relay_handoff(
    id: &str,
    relay: Relay,
    motion: &crate::motion::owned::Owned,
) -> Widget {
    let Relay {
        from,
        to,
        lines,
        brief,
        received,
        rest,
    } = relay;
    let id = id.to_owned();
    let motion = motion.clone();
    crate::motion::Sampled::new(move |window, cx| {
        let toggle = received
            .as_ref()
            .map(|received| received.toggle(&motion, window, cx));
        let body = received
            .as_ref()
            .and_then(|received| received.fold_framed(rest, &motion, window, cx));
        kids!(
            vstack().fill_width().gap(4.0),
            capsule_row(ss!("relay-{id}"), from, to, false, toggle, cx),
            ..lines.into_iter().enumerate().map(|(index, line)| {
                let tint = if line.warning {
                    cx.theme().warning_foreground
                } else {
                    cx.theme().muted_foreground
                };
                capsule_note(ss!("relay-note-{id}-{index}"), line.text, tint, cx)
            }),
            ..brief.map(|brief| {
                block()
                    .fill_width()
                    .pad_top(4.0)
                    .dbg(format!("relay-brief-{id}"))
                    .child(super::callback_card::brief_card(brief, cx))
            }),
            ..body
        )
        .widget()
    })
    .widget()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MessageTag {
    SettingsKept,
    ContextWindow(u64),
}

impl MessageTag {
    pub(crate) fn of(content: &tcode_core::session::EntryContent) -> Option<Self> {
        use tcode_core::session::EntryContent;

        match content {
            EntryContent::SettingsKept => Some(Self::SettingsKept),
            EntryContent::ContextWindowChanged { window } => Some(Self::ContextWindow(*window)),
            _ => None,
        }
    }
}

pub(crate) fn message_tags(entry_id: &str, tags: &[MessageTag], cx: &ClientUi) -> Widget {
    hstack()
        .justify_end()
        .flex_wrap()
        .gap(6.0)
        .children(tags.iter().enumerate().map(|(index, tag)| {
            let (label, tooltip, warning, name) = match tag {
                MessageTag::SettingsKept => (
                    ts!("settings_kept_tag"),
                    ts!("settings_kept"),
                    true,
                    "settings-kept",
                ),
                MessageTag::ContextWindow(window) => {
                    let window = agent::context_window::format(*window);
                    (
                        ts!("context_window_tag", window = window.as_str()),
                        ts!("context_window_changed", window = window.as_str()),
                        false,
                        "context-window",
                    )
                }
            };
            let tag = hstack()
                .fixed()
                .gap(4.0)
                .items_center()
                .pad_x(7.)
                .pad_y(1.)
                .round(crate::material::radius_chip(cx))
                .background(cx.theme().foreground.opacity(0.06))
                .text_xs_tok(cx)
                .ink(cx.theme().muted_foreground)
                .child(label)
                .when(warning, |tag| {
                    tag.child(
                        Icon::new(IconName::Info)
                            .xsmall()
                            .ink(crate::material::StatusTone::Warning.foreground(cx)),
                    )
                });
            tag.id(ss!("message-tag-{entry_id}-{index}"))
                .dbg(format!("message-tag-{name}-{entry_id}"))
                .with_text_tooltip(tooltip)
        }))
        .widget()
}

pub(crate) fn rewind_failure(key: &str, label: String, cx: &ClientUi) -> Widget {
    block()
        .dbg(format!("rewind-failure-{key}"))
        .min_width(0.0)
        .flex_shrink(1.)
        .pad_x(4.0)
        .text_xs_tok(cx)
        .ink(cx.theme().warning_foreground)
        .child(label)
        .widget()
}

pub(crate) struct Said<'a> {
    pub(crate) key: &'a str,
    pub(crate) icon: IconName,
    pub(crate) tint: fuju::Color,
    pub(crate) message: &'a str,
}

pub(crate) fn said_line(said: Said<'_>, motion: &crate::motion::owned::Owned) -> Widget {
    let Said {
        key,
        icon,
        tint,
        message,
    } = said;
    let key = key.to_owned();
    let message = message.trim().to_owned();
    let motion = motion.clone();
    crate::motion::Sampled::new(move |window, cx| {
        let label = motion.cross_fade(
            ss!("{key}-label"),
            message,
            window,
            cx,
            |message: &String, _, _| block().child(message.clone()).widget(),
        );
        kids!(
            hstack()
                .id_dbg(SmolStr::from(key))
                .fill_width()
                .justify_center()
                .items_start()
                .gap(6.0)
                .pad_x(16.0)
                .text_xs_tok(cx)
                .muted_fg(cx),
            line_mark(Icon::new(icon).ink(tint), cx),
            block().min_width(0.0).flex_shrink(1.).child(label)
        )
        .widget()
    })
    .widget()
}

pub(crate) fn alert_line(id: String, label: String, cx: &ClientUi) -> Widget {
    kids!(
        hstack()
            .id_dbg(SmolStr::from(id))
            .fill_width()
            .gap(6.0)
            .items_start()
            .text_xs_tok(cx)
            .ink(cx.theme().warning_foreground),
        line_mark(Icon::new(IconName::TriangleAlert).xsmall(), cx),
        block().min_width(0.0).grow().child(label)
    )
    .widget()
}

fn line_mark(icon: Icon, cx: &ClientUi) -> Block {
    block()
        .fixed()
        .height(cx.theme().tokens.typography.xs.line_height)
        .horizontal()
        .items_center()
        .child(icon)
}

pub(crate) struct Expandable<'a> {
    pub(crate) key: &'a str,
    pub(crate) label: String,
    pub(crate) texts: Vec<String>,
    pub(crate) expanded: bool,
}

pub(crate) fn expandable_alert(
    line: Expandable<'_>,
    on_toggle: impl Fn(&Activation, &mut Surface, &mut ClientUi) + 'static,
    motion: &crate::motion::owned::Owned,
) -> Widget {
    let Expandable {
        key,
        label,
        texts,
        expanded,
    } = line;
    let key = key.to_owned();
    let motion = motion.clone();
    crate::motion::Sampled::new(move |window, cx| {
        let theme = cx.theme();
        let (warning, fill) = (theme.warning_foreground, theme.warning_subtle);
        let radius = crate::material::radius_card(cx);
        let header = kids!(
            crate::material::accessible_clickable(
                hstack(),
                ss!("{key}-toggle"),
                Role::Button,
                label.clone(),
                cx,
            )
            .dbg(format!("{key}-toggle"))
            .aria_expanded(expanded)
            .full_min()
            .gap(6.0)
            .items_center()
            .pointer()
            .text_xs_tok(cx)
            .ink(warning)
            .pad_x(11.)
            .pad_y(7.)
            .round(radius)
            .background(fill)
            .on_activate(on_toggle),
            Icon::new(IconName::TriangleAlert).fixed().xsmall(),
            block().min_width(0.0).flex_shrink(1.).child(label.clone()),
            crate::widgets::Chevron::new(ss!("{key}-chevron"), expanded)
                .owned(&motion)
                .ink(warning)
        );
        let body = motion.fold_if(format!("{key}-fold"), expanded, window, cx, |_, cx| {
            block()
                .id_dbg(ss!("{key}-body"))
                .fill_width()
                .max_height(BODY_MAX_HEIGHT)
                .overflow_y_scroll_area()
                .child(
                    vstack()
                        .fill_width()
                        .gap(4.0)
                        .pad_left(31.)
                        .text_xs_tok(cx)
                        .muted_fg(cx)
                        .children(
                            texts
                                .iter()
                                .map(|text| block().fill_width().child(text.clone())),
                        ),
                )
        });
        kids!(vstack().fill_width().gap(4.0), header, ..body).widget()
    })
    .widget()
}

pub(crate) enum WithheldRead {
    Offered(ClickHandler),
    Loading(ClickHandler),
    Failed(String, ClickHandler),
}

pub(crate) fn withheld_placeholder(
    id: &str,
    bytes: u64,
    read: Option<WithheldRead>,
    cx: &ClientUi,
) -> impl crate::scene::IntoWidget {
    let size = crate::thread_export::format_size(bytes);
    let control_id = format!("withheld-{id}-read");
    let (label, control) = match read {
        None => (t!("record_withheld", size = size), None),
        Some(WithheldRead::Offered(load)) => (
            t!("record_withheld", size = size),
            Some((t!("load_record"), load)),
        ),
        Some(WithheldRead::Loading(cancel)) => (
            t!("record_loading", size = size),
            Some((t!("cancel_record_load"), cancel)),
        ),
        Some(WithheldRead::Failed(error, load)) => (
            t!("record_load_failed", size = size, error = error),
            Some((t!("load_record"), load)),
        ),
    };
    kids!(
        hstack()
            .id_dbg(ss!("withheld-{id}"))
            .fill_width()
            .gap(10.)
            .items_center()
            .pad_x(12.)
            .pad_y(8.)
            .round(crate::material::radius_card(cx))
            .border(1.)
            .border_dashed()
            .border_color(cx.theme().border)
            .text_token(&cx.theme().tokens.typography.sm)
            .muted_fg(cx),
        block().min_width(0.0).grow().child(label.into_owned()),
        ..control.map(|(action, on_click)| {
            let action = SmolStr::from(action.into_owned());
            Button::new_dbg(SmolStr::from(control_id))
                .ghost()
                .outline_xs()
                .fixed()
                .aria_label(action.clone())
                .text_xs_tok(cx)
                .on_activate(on_click)
                .child(action)
        })
    )
}

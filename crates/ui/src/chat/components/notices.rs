use crate::ui_prelude::*;

use crate::chat::model::one_line;
use gpui::{ClickEvent, Div, Role, Stateful};
use gpui_base::StyledExt as _;

use super::changed_files::ClickHandler;

crate::tr_scope!("chat.");

const BODY_MAX_HEIGHT: f32 = 320.;

pub(crate) struct Capsule {
    pub(crate) glyph: Option<Icon>,
    pub(crate) label: String,
    pub(crate) role: Option<String>,
    pub(crate) back: Option<(String, ClickHandler)>,
}

fn capsule(id: SharedString, capsule: Capsule, warning: bool, cx: &App) -> AnyElement {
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
    let content = |pill: Div| {
        kids!(
            pill.min_w_0()
                .items_center()
                .gap(spacing.xs + px(2.))
                .px(spacing.sm + px(5.))
                .py(px(3.))
                .rounded_full()
                .bg(fill)
                .text_color(theme.foreground)
                .font_medium(),
            ..glyph.map(|glyph| glyph.flex_none()),
            fade_box(label),
            ..role.map(|role| {
                div()
                    .flex_none()
                    .font_normal()
                    .text_color(theme.muted_foreground)
                    .child(role)
            })
        )
    };
    match back {
        None => content(h_flex()).into_any_element(),
        Some((name, on_press)) => {
            let tooltip = name.clone();
            crate::material::accessible_clickable(
                content(h_flex()).child(
                    Icon::new(IconName::Undo2)
                        .size(px(13.))
                        .flex_none()
                        .text_color(tint),
                ),
                id.clone(),
                Role::Button,
                name,
                cx,
            )
            .dbg(id.to_string())
            .cursor_pointer()
            .hover(move |pill| pill.bg(hover))
            .on_click(move |event, window, cx| on_press(event, window, cx))
            .with_text_tooltip(tooltip)
            .into_any_element()
        }
    }
}

pub(crate) fn capsule_row(
    id: SharedString,
    from: Option<Capsule>,
    to: Capsule,
    warning: bool,
    trailing: Option<AnyElement>,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let from_id = ss!("{id}-from");
    let to_id = ss!("{id}-to");
    kids!(
        h_flex()
            .id_dbg(id.clone())
            .w_full()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap_2()
            .text_token(&theme.tokens.typography.xs)
            .text_color(muted)
            .when_some(from, |row, from| {
                kids!(
                    row,
                    capsule(from_id, from, warning, cx),
                    Icon::new(IconName::ArrowRight)
                        .size(px(15.))
                        .text_color(muted)
                )
            }),
        capsule(to_id, to, warning, cx),
        ..trailing
    )
}

pub(crate) fn capsule_note(
    id: SharedString,
    text: String,
    tint: gpui::Hsla,
    cx: &App,
) -> Stateful<Div> {
    h_flex()
        .id(id.clone())
        .dbg(id)
        .w_full()
        .justify_center()
        .text_xs_tok(cx)
        .text_color(tint)
        .child(div().min_w_0().text_center().child(text))
}

pub(crate) struct Actor {
    pub(crate) title: SharedString,
    pub(crate) machine: Option<String>,
    pub(crate) on_open: Option<ClickHandler>,
}

pub(crate) fn thread_title(
    id: String,
    title: SharedString,
    on_open: Option<ClickHandler>,
    cx: &App,
) -> impl gpui::IntoElement {
    crate::material::accessible_clickable(
        div(),
        SharedString::from(id.clone()),
        Role::Link,
        title.clone(),
        cx,
    )
    .dbg(id)
    .min_w_0()
    .flex_shrink_1()
    .overflow_hidden()
    .font_medium()
    .text_color(cx.theme().foreground)
    .child(fade_text(title))
    .when_some(on_open, |link, on_open| {
        link.cursor_pointer()
            .hover(|link| link.underline())
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                on_open(event, window, cx)
            })
            .with_text_tooltip(tr!("tools.open_thread"))
    })
}

pub(crate) fn with_machine(
    row: gpui::Div,
    link: impl gpui::IntoElement,
    machine: Option<String>,
    cx: &App,
) -> gpui::Div {
    kids!(
        row,
        link,
        ..machine.map(|machine| crate::material::chip(machine, cx).flex_none())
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
    pub(crate) at: Option<SharedString>,
    pub(crate) open: Option<ClickHandler>,
    pub(crate) received: Option<crate::material::event_card::Received>,
}

pub(crate) fn activity_line(
    activity: Activity,
    motion: &crate::motion::owned::Owned,
) -> AnyElement {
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
        let whole = actor.is_none() && detail.is_some();
        let (before, after) = sentence.split_once(ACTOR).unwrap_or(("", &sentence));
        let mut said = h_flex()
            .min_w_0()
            .flex_shrink_1()
            .gap_1()
            .items_center()
            .child_if(!before.trim().is_empty(), || {
                div().flex_none().child(before.trim().to_owned())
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
        let after = after.trim().to_owned();
        let said = said.child_if(!after.is_empty(), || {
            div()
                .min_w_0()
                .flex_shrink_1()
                .when(tone.is_some(), |text| text.text_color(tint))
                .child(if whole {
                    after.into_any_element()
                } else {
                    fade_text(after).into_any_element()
                })
        });
        let detail = detail.map(|detail| {
            div()
                .min_w_0()
                .flex_shrink_1()
                .when(whole, |text| text.flex_1())
                .dbg(format!("activity-detail-{key}"))
                .child(fade_text(tr_s!(
                    "chat.detail_suffix",
                    detail = one_line(&detail)
                )))
        });
        let chevron = received.as_ref().map(|received| {
            crate::widgets::Chevron::owned_icon(
                &motion,
                ss!("{key}-chevron"),
                received.expanded,
                window,
                cx,
            )
            .flex_none()
            .size(px(13.))
        });
        let open = open.map(|on_open| {
            let label = SharedString::from(tr_s!("agents.open_child"));
            crate::material::accessible_clickable(
                div(),
                ss!("activity-open-{key}"),
                Role::Link,
                label.clone(),
                cx,
            )
            .dbg(format!("activity-open-{key}"))
            .flex_none()
            .cursor_pointer()
            .hover(|link| link.underline())
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                on_open(event, window, cx)
            })
            .child(label)
        });
        let line = kids!(
            h_flex()
                .id_dbg(ss!("activity-{key}"))
                .full_min()
                .gap_1p5()
                .items_center()
                .text_xs_tok(cx)
                .text_color(muted),
            Icon::new(icon).flex_none().size(px(13.)).text_color(tint),
            kids!(
                h_flex().min_w_0().flex_shrink_1().items_center(),
                said,
                ..detail
            ),
            ..chevron,
            div().flex_1(),
            ..open,
            ..at.map(|at| div().flex_none().child(at))
        );
        let line = match &received {
            Some(received) => {
                let on_toggle = received.on_toggle.clone();
                line.aria_expanded(received.expanded)
                    .cursor_pointer()
                    .on_click(move |event, window, cx| on_toggle(event, window, cx))
                    .into_any_element()
            }
            None => line.into_any_element(),
        };
        let fold = received
            .as_ref()
            .and_then(|received| received.fold_below(&motion, window, cx));
        kids!(v_flex().w_full(), line, ..fold).into_any_element()
    })
    .into_any_element()
}

pub(crate) struct ModelChange {
    pub(crate) from: Option<Capsule>,
    pub(crate) to: Capsule,
    pub(crate) rerouted: Option<String>,
}

pub(crate) fn model_change(id: &str, change: ModelChange, cx: &App) -> AnyElement {
    let ModelChange { from, to, rerouted } = change;
    let muted = cx.theme().muted_foreground;
    v_flex()
        .w_full()
        .gap_1()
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
        .into_any_element()
}

pub(crate) struct Relay {
    pub(crate) from: Option<Capsule>,
    pub(crate) to: Capsule,
    pub(crate) lines: Vec<RelayLine>,
    pub(crate) brief: Option<super::callback_card::Brief>,
    pub(crate) received: Option<crate::material::event_card::Received>,
    pub(crate) rest: Option<AnyElement>,
}

pub(crate) struct RelayLine {
    pub(crate) text: String,
    pub(crate) warning: bool,
}

pub(crate) fn relay_handoff(
    id: &str,
    relay: Relay,
    motion: &crate::motion::owned::Owned,
) -> AnyElement {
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
            v_flex().w_full().gap_1(),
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
                div()
                    .w_full()
                    .pt_1()
                    .dbg(format!("relay-brief-{id}"))
                    .child(super::callback_card::brief_card(brief, cx))
            }),
            ..body
        )
        .into_any_element()
    })
    .into_any_element()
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

pub(crate) fn message_tags(entry_id: &str, tags: &[MessageTag], cx: &App) -> AnyElement {
    h_flex()
        .justify_end()
        .flex_wrap()
        .gap_1p5()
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
            let tag = h_flex()
                .flex_none()
                .gap_1()
                .items_center()
                .px(px(7.))
                .py(px(1.))
                .rounded(crate::material::radius_chip(cx))
                .bg(cx.theme().foreground.opacity(0.06))
                .text_xs_tok(cx)
                .text_color(cx.theme().muted_foreground)
                .child(label)
                .when(warning, |tag| {
                    tag.child(
                        Icon::new(IconName::Info)
                            .xsmall()
                            .text_color(crate::material::StatusTone::Warning.foreground(cx)),
                    )
                });
            tag.id(ss!("message-tag-{entry_id}-{index}"))
                .dbg(format!("message-tag-{name}-{entry_id}"))
                .with_text_tooltip(tooltip)
        }))
        .into_any_element()
}

pub(crate) fn rewind_failure(key: &str, label: String, cx: &App) -> AnyElement {
    let tooltip = label.clone();
    h_flex()
        .id_dbg(ss!("rewind-failure-{key}"))
        .min_w_0()
        .flex_shrink_1()
        .px_1()
        .items_center()
        .text_xs_tok(cx)
        .text_color(cx.theme().warning_foreground)
        .child(fade_text(label))
        .with_text_tooltip(tooltip)
        .into_any_element()
}

pub(crate) struct Said<'a> {
    pub(crate) key: &'a str,
    pub(crate) icon: IconName,
    pub(crate) tint: gpui::Hsla,
    pub(crate) message: &'a str,
    pub(crate) body: Option<&'a str>,
    pub(crate) expanded: bool,
}

pub(crate) fn said_line(
    said: Said<'_>,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    motion: &crate::motion::owned::Owned,
) -> AnyElement {
    let Said {
        key,
        icon,
        tint,
        message,
        body,
        expanded,
    } = said;
    let key = key.to_owned();
    let message = message.to_owned();
    let detail = body.unwrap_or(&message).to_owned();
    let multiline = detail.contains('\n');
    let motion = motion.clone();
    let on_toggle = std::rc::Rc::new(on_toggle);
    crate::motion::Sampled::new(move |window, cx| {
        let cut = window.use_keyed_state(ss!("{key}-cut"), cx, |_, _| false);
        let label = motion.cross_fade(
            ss!("{key}-label"),
            message.clone(),
            window,
            cx,
            |message: &String, _, _| {
                div()
                    .clip_min()
                    .child(fade_text(message.clone()).reporting_cut(cut.clone()))
                    .into_any_element()
            },
        );
        let content = [
            Icon::new(icon)
                .flex_none()
                .text_color(tint)
                .into_any_element(),
            div()
                .min_w_0()
                .flex_shrink_1()
                .child(label)
                .into_any_element(),
        ];
        let line_id = ss!("{key}-line");
        let line = if *cut.read(cx) || multiline || expanded {
            let on_toggle = on_toggle.clone();
            crate::material::accessible_clickable(
                h_flex(),
                line_id.clone(),
                Role::Button,
                message.clone(),
                cx,
            )
            .aria_expanded(expanded)
            .cursor_pointer()
            .on_click(move |event, window, cx| on_toggle(event, window, cx))
            .min_w_0()
            .flex_shrink_1()
            .gap_1p5()
            .items_center()
            .children(content)
            .into_any_element()
        } else {
            h_flex()
                .id(line_id.clone())
                .min_w_0()
                .flex_shrink_1()
                .gap_1p5()
                .items_center()
                .children(content)
                .into_any_element()
        };
        let body = motion.fold_if(format!("{key}-fold"), expanded, window, cx, |_, cx| {
            super::disclosure::disclosure_body(&key, &detail, cx)
        });
        kids!(
            v_flex()
                .id_dbg(SharedString::from(key.clone()))
                .w_full()
                .gap_1(),
            h_flex()
                .w_full()
                .justify_center()
                .px_4()
                .text_xs_tok(cx)
                .muted_fg(cx)
                .child(line),
            ..body
        )
        .into_any_element()
    })
    .into_any_element()
}

pub(crate) fn alert_line(id: String, label: String, cx: &App) -> AnyElement {
    kids!(
        h_flex()
            .id_dbg(SharedString::from(id))
            .w_full()
            .gap_1p5()
            .items_start()
            .text_xs_tok(cx)
            .text_color(cx.theme().warning_foreground),
        alert_mark(cx),
        div().min_w_0().flex_1().child(label)
    )
    .into_any_element()
}

fn alert_mark(cx: &App) -> impl gpui::IntoElement {
    div()
        .flex_none()
        .h(cx.theme().tokens.typography.xs.line_height)
        .flex()
        .items_center()
        .child(Icon::new(IconName::TriangleAlert).xsmall())
}

pub(crate) struct Expandable<'a> {
    pub(crate) key: &'a str,
    pub(crate) label: String,
    pub(crate) texts: Vec<String>,
    pub(crate) expanded: bool,
}

pub(crate) fn expandable_alert(
    line: Expandable<'_>,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    motion: &crate::motion::owned::Owned,
) -> AnyElement {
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
                h_flex(),
                ss!("{key}-toggle"),
                Role::Button,
                label.clone(),
                cx,
            )
            .dbg(format!("{key}-toggle"))
            .aria_expanded(expanded)
            .full_min()
            .gap_1p5()
            .items_center()
            .cursor_pointer()
            .text_xs_tok(cx)
            .text_color(warning)
            .px(px(11.))
            .py(px(7.))
            .rounded(radius)
            .bg(fill)
            .on_click(on_toggle),
            Icon::new(IconName::TriangleAlert).xsmall(),
            div()
                .min_w_0()
                .flex_shrink_1()
                .overflow_hidden()
                .child(fade_text(label.clone())),
            crate::widgets::Chevron::new(ss!("{key}-chevron"), expanded)
                .owned(&motion)
                .text_color(warning)
        );
        let body = motion.fold_if(format!("{key}-fold"), expanded, window, cx, |_, cx| {
            div()
                .id_dbg(ss!("{key}-body"))
                .w_full()
                .max_h(px(BODY_MAX_HEIGHT))
                .overflow_y_scroll_area()
                .child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .pl(px(31.))
                        .text_xs_tok(cx)
                        .muted_fg(cx)
                        .children(texts.iter().map(|text| div().w_full().child(text.clone()))),
                )
        });
        kids!(v_flex().w_full().gap_1(), header, ..body).into_any_element()
    })
    .into_any_element()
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
    cx: &App,
) -> impl gpui::IntoElement {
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
        h_flex()
            .id_dbg(ss!("withheld-{id}"))
            .w_full()
            .gap(px(10.))
            .items_center()
            .px(px(12.))
            .py(px(8.))
            .rounded(crate::material::radius_card(cx))
            .border_1()
            .border_dashed()
            .border_color(cx.theme().border)
            .text_token(&cx.theme().tokens.typography.sm)
            .muted_fg(cx),
        div().min_w_0().flex_1().child(label.into_owned()),
        ..control.map(|(action, on_click)| {
            let action = SharedString::from(action.into_owned());
            Button::new_dbg(SharedString::from(control_id))
                .ghost()
                .outline_xs()
                .flex_none()
                .aria_label(action.clone())
                .text_xs_tok(cx)
                .on_click(on_click)
                .child(action)
        })
    )
}

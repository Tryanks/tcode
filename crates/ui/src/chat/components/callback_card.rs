use crate::composer::{question_custom_box, question_option_row, question_send_tooltip};
use crate::ui_prelude::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use crate::markdown::{MarkdownState, MarkdownView};
use crate::material::{StatusTone, event_card};
use crate::widgets::input::{Textarea, TextareaState};
use agent::{ApprovalRequest, UserInputQuestion};
use gpui::{Div, Role};
use tcode_core::notice::OrchestrateCallback;

use super::super::model::one_line;

crate::tr_scope!("chat.callback_card.");
const BODY_MAX_HEIGHT: f32 = 320.;
/// Lines of body a card shows before "Show all": another thread's message
/// stays short in the timeline.
const CLAMP_LINES: f32 = 3.;
const LINE_COLUMNS: usize = 64;

pub(crate) enum Tile {
    Glyph(Box<Icon>),
    Icon(IconName),
}

pub(crate) struct Sender {
    pub(crate) tile: Tile,
    pub(crate) title: SharedString,
    pub(crate) machine: Option<String>,
    pub(crate) on_open: Option<event_card::Toggle>,
}

pub(crate) enum Body {
    Markdown {
        state: Entity<MarkdownState>,
        image_host: crate::store::ImageHost,
        cwd: PathBuf,
        text: String,
    },
    Text(String),
    /// Short provider-written text, such as an approval's title, read as
    /// markdown without a directory to resolve links or images against.
    Inline {
        state: Entity<MarkdownState>,
        text: String,
    },
}

impl Body {
    fn text(&self) -> &str {
        match self {
            Self::Markdown { text, .. } | Self::Text(text) | Self::Inline { text, .. } => text,
        }
    }
}

pub(crate) struct Fold {
    pub(crate) key: String,
    pub(crate) label: SharedString,
    pub(crate) text: SharedString,
    pub(crate) expanded: bool,
    pub(crate) on_toggle: event_card::Toggle,
}

pub(crate) type NoteOverflow = Rc<dyn Fn(bool, &mut App)>;

/// Whether the body, drawn clamped, was taller than the clamp, and where to
/// say so when a later drawing finds otherwise.
pub(crate) struct Overflow {
    pub(crate) known: bool,
    pub(crate) note: NoteOverflow,
}

pub(crate) struct MessageCard {
    pub(crate) key: String,
    pub(crate) sender: Sender,
    pub(crate) kind: SharedString,
    pub(crate) delivery: Option<SharedString>,
    pub(crate) at: Option<SharedString>,
    pub(crate) chip: Option<(StatusTone, SharedString)>,
    pub(crate) body: Option<Body>,
    pub(crate) attachments: Option<AnyElement>,
    pub(crate) fold: Option<Fold>,
    pub(crate) received: Option<event_card::Received>,
    pub(crate) request: Option<CallbackRequest>,
    pub(crate) expanded: bool,
    pub(crate) on_expand: event_card::Toggle,
    pub(crate) overflow: Overflow,
    pub(crate) motion: crate::motion::owned::Owned,
}

pub(crate) enum CallbackRequest {
    Unknown,
    Approval {
        request: ApprovalRequest,
        answerable: bool,
        refusal: SharedString,
        enabled: bool,
        decide: crate::composer::Decide,
    },
    Question(QuestionForm),
    Settled(Vec<String>),
    Gone,
    Elsewhere(SharedString),
}

pub(crate) enum QuestionAction {
    Choose(String),
    Go(isize),
    SendTyped,
    Confirm,
}

pub(crate) struct QuestionForm {
    pub(crate) questions: Vec<UserInputQuestion>,
    pub(crate) index: usize,
    pub(crate) selections: HashMap<String, Vec<String>>,
    pub(crate) input: Entity<TextareaState>,
    pub(crate) enabled: bool,
    pub(crate) act: Act,
}

pub(crate) type Act = Rc<dyn Fn(QuestionAction, &mut Window, &mut App)>;

fn columns(text: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(text)
}

pub(crate) fn fits_one_line(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty() && !text.contains('\n') && columns(text) <= LINE_COLUMNS
}

impl MessageCard {
    fn compact(&self) -> bool {
        self.attachments.is_none()
            && self.fold.is_none()
            && self.received.is_none()
            && self.request.is_none()
            && self.chip.is_none()
            && self.body.as_ref().is_some_and(|body| {
                !matches!(body, Body::Inline { .. }) && fits_one_line(body.text())
            })
    }
}

fn avatar(tile: Tile, cx: &App) -> Div {
    match tile {
        Tile::Glyph(glyph) => event_card::avatar(*glyph, cx),
        Tile::Icon(icon) => event_card::avatar(Icon::new(icon), cx),
    }
}

fn header(
    key: &str,
    sender: Sender,
    kind: SharedString,
    chip: Option<(StatusTone, SharedString)>,
    at: Option<SharedString>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let Sender {
        tile,
        title,
        machine,
        on_open,
    } = sender;
    let on_open = on_open.map(|on_open| {
        Box::new(
            move |event: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                on_open(event, window, cx)
            },
        ) as super::changed_files::ClickHandler
    });
    kids!(
        event_card::comment_header(cx),
        avatar(tile, cx),
        kids!(
            h_flex().grow_min().gap_1p5().items_center(),
            div()
                .min_w_0()
                .flex_shrink_1()
                .text_token(&theme.tokens.typography.sm)
                .child(super::notices::thread_title(
                    format!("callback-card-title-{key}"),
                    title,
                    on_open,
                    cx,
                )),
            ..machine.map(|machine| crate::material::chip(machine, cx).flex_none()),
            div()
                .flex_none()
                .text_color(theme.muted_foreground)
                .child(SharedString::from(format!("· {kind}")))
        ),
        ..chip.map(|(tone, label)| {
            crate::material::status_chip(tone, label, cx).dbg(format!("callback-card-chip-{key}"))
        }),
        ..at.map(|at| {
            div()
                .flex_none()
                .text_color(theme.muted_foreground)
                .child(at)
        })
    )
}

/// The body in full, or, given `clamp`, the lines of text it renders cut to
/// [`CLAMP_LINES`], with the drawn height measured against the cut. Read as
/// plain lines every line is as tall as the next, so the cut falls between
/// two lines; markdown's block gaps would put it through one.
fn body_element(body: Body, clamp: Option<Overflow>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let frame = div()
        .w_full()
        .text_body(false, cx)
        .text_color(theme.foreground);
    let Some(Overflow { known, note }) = clamp else {
        let content = match body {
            Body::Markdown {
                state,
                image_host,
                cwd,
                ..
            } => MarkdownView::new(&state)
                .selectable(true)
                .compact_headings(true)
                .image_host(image_host)
                .base_dir(&cwd)
                .into_any_element(),
            Body::Text(text) => div().child(text).into_any_element(),
            Body::Inline { state, .. } => MarkdownView::new(&state)
                .selectable(true)
                .compact_headings(true)
                .into_any_element(),
        };
        return frame.child(content).into_any_element();
    };
    let text = match body {
        Body::Markdown { state, text, .. } | Body::Inline { state, text } => {
            let rendered = state.read(cx).rendered_text();
            if rendered.trim().is_empty() {
                text
            } else {
                rendered
            }
        }
        Body::Text(text) => text,
    };
    let text = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let limit = theme.tokens.typography.sm.line_height * CLAMP_LINES;
    frame
        .max_h(limit)
        .overflow_hidden()
        .on_children_prepainted(move |bounds, _, cx| {
            let Some(drawn) = bounds.first() else {
                return;
            };
            let over = drawn.size.height > limit + px(0.5);
            if over != known {
                note(over, cx);
            }
        })
        .child(div().w_full().flex_none().child(text))
        .into_any_element()
}

fn body_frame(key: &str, shown: AnyElement, expanded: bool) -> AnyElement {
    if expanded {
        div()
            .id(ss!("callback-body-{key}"))
            .w_full()
            .max_h(px(BODY_MAX_HEIGHT))
            .overflow_y_scroll_area()
            .dbg(format!("callback-card-body-{key}"))
            .child(shown)
            .into_any_element()
    } else {
        div()
            .w_full()
            .dbg(format!("callback-card-body-{key}"))
            .child(shown)
            .into_any_element()
    }
}

pub(crate) struct Brief {
    pub(crate) key: String,
    pub(crate) body: Body,
    pub(crate) expanded: bool,
    pub(crate) on_expand: event_card::Toggle,
    pub(crate) overflow: Overflow,
}

pub(super) fn brief_card(brief: Brief, cx: &App) -> AnyElement {
    let Brief {
        key,
        body,
        expanded,
        on_expand,
        overflow,
    } = brief;
    let long = overflow.known;
    let shown = body_element(body, (!expanded).then_some(overflow), cx);
    kids!(
        event_card::comment_card(cx).gap(event_card::Beat::Meta.space()),
        body_frame(&key, shown, expanded),
        ..long.then(|| {
            h_flex()
                .text_xs_tok(cx)
                .text_color(cx.theme().muted_foreground)
                .child(expand_link(&key, expanded, on_expand, cx))
        })
    )
    .into_any_element()
}

fn expand_link(
    key: &str,
    expanded: bool,
    on_expand: event_card::Toggle,
    cx: &App,
) -> impl gpui::IntoElement {
    let label: SharedString = t_if!(expanded, "show_less", "show_all").into_owned().into();
    crate::material::accessible_clickable(
        div(),
        ss!("callback-card-toggle-{key}"),
        Role::Button,
        label.clone(),
        cx,
    )
    .aria_expanded(expanded)
    .dbg(format!("callback-card-toggle-{key}"))
    .flex_none()
    .cursor_pointer()
    .hover(|link| link.underline())
    .on_click(move |event, window, cx| on_expand(event, window, cx))
    .child(label)
}

pub(crate) fn message_card(card: MessageCard) -> AnyElement {
    let compact = card.compact();
    crate::motion::Sampled::new(move |window, cx| {
        let MessageCard {
            key,
            sender,
            kind,
            delivery,
            at,
            chip,
            body,
            attachments,
            fold,
            received,
            request,
            expanded,
            on_expand,
            overflow,
            motion,
        } = card;
        let header = header(&key, sender, kind, chip, at, cx);

        let form_shown = matches!(request, Some(CallbackRequest::Question(_)));
        let long = !compact && overflow.known;
        let body = body.filter(|_| !form_shown).map(|body| {
            let shown = if compact {
                div()
                    .min_w_0()
                    .text_body(false, cx)
                    .text_color(cx.theme().foreground)
                    .child(fade_text(one_line(body.text())))
                    .into_any_element()
            } else {
                body_element(body, (!expanded).then_some(overflow), cx)
            };
            event_card::under_header(event_card::Beat::Body)
                .child(body_frame(&key, shown, expanded))
        });
        let attachments = attachments
            .map(|attachments| event_card::under_header(event_card::Beat::Body).child(attachments));
        let fold = fold.map(|fold| {
            event_card::under_header(event_card::Beat::Body)
                .child(appended_footer(fold, &motion, window, cx))
        });

        let mut decided = None;
        let mut note = None;
        let mut actions = None;
        match request {
            None | Some(CallbackRequest::Unknown) => {}
            Some(CallbackRequest::Approval {
                request,
                answerable,
                refusal,
                enabled,
                decide,
            }) => {
                if answerable {
                    actions = Some(
                        crate::composer::approval_decisions(
                            &format!("callback-approval-{key}"),
                            &request,
                            enabled,
                            false,
                            &motion,
                            decide,
                        )
                        .into_any_element(),
                    );
                } else {
                    decided =
                        Some(crate::typography::secondary(refusal, false, cx).into_any_element());
                }
            }
            Some(CallbackRequest::Question(form)) => {
                actions = Some(question_form(&key, form, &motion, cx));
            }
            Some(CallbackRequest::Settled(lines)) => {
                decided = Some(settled(&key, lines, cx).into_any_element());
            }
            Some(CallbackRequest::Elsewhere(text)) => {
                note = Some(
                    div()
                        .min_w_0()
                        .dbg(format!("callback-card-elsewhere-{key}"))
                        .child(text)
                        .into_any_element(),
                );
            }
            Some(CallbackRequest::Gone) => {
                note = Some(
                    div()
                        .flex_none()
                        .dbg(format!("callback-card-gone-{key}"))
                        .child(t!("no_longer_pending"))
                        .into_any_element(),
                );
            }
        }
        let decided =
            decided.map(|decided| event_card::under_header(event_card::Beat::Body).child(decided));
        let actions = actions
            .map(|actions| event_card::under_header(event_card::Beat::Actions).child(actions));

        let meta = event_card::meta_line(
            delivery
                .map(|delivery| {
                    div()
                        .min_w_0()
                        .child(fade_text(delivery))
                        .into_any_element()
                })
                .into_iter()
                .chain(note)
                .chain(long.then(|| expand_link(&key, expanded, on_expand, cx).into_any_element()))
                .chain(
                    received
                        .as_ref()
                        .map(|received| received.trailing_toggle(&motion, window, cx)),
                )
                .collect(),
            cx,
        )
        .map(|meta| event_card::under_header(event_card::Beat::Meta).child(meta));
        let received_fold = received
            .as_ref()
            .and_then(|received| received.fold_under(&motion, window, cx));

        kids!(
            event_card::comment_card(cx).dbg(format!("callback-card-{key}")),
            header,
            ..body,
            ..attachments,
            ..fold,
            ..decided,
            ..actions,
            ..meta,
            ..received_fold
        )
        .into_any_element()
    })
    .into_any_element()
}

pub(crate) fn appended_footer(
    fold: Fold,
    motion: &crate::motion::owned::Owned,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Fold {
        key,
        label,
        text,
        expanded,
        on_toggle,
    } = fold;
    let muted = cx.theme().muted_foreground;
    let row = kids!(
        crate::material::accessible_clickable(
            h_flex(),
            ss!("{key}-toggle"),
            Role::Button,
            label.clone(),
            cx,
        )
        .aria_expanded(expanded)
        .dbg(key.clone())
        .min_w_0()
        .gap_1()
        .items_center()
        .text_xs_tok(cx)
        .text_color(muted)
        .cursor_pointer()
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            on_toggle(event, window, cx)
        }),
        div().min_w_0().child(fade_text(label)),
        crate::widgets::Chevron::owned_icon(motion, ss!("{key}-chevron"), expanded, window, cx)
            .flex_none()
            .size(px(13.))
    );
    let text = appended_text(&text).to_owned();
    let body = motion.fold_if(key, expanded, window, cx, |_, cx| {
        div()
            .w_full()
            .pt(event_card::Beat::Fold.space())
            .text_xs_tok(cx)
            .text_color(cx.theme().muted_foreground)
            .child(text)
    });
    kids!(v_flex().w_full().items_start(), row, ..body).into_any_element()
}

fn appended_text(footer: &str) -> &str {
    let footer = footer.trim_start();
    footer.strip_prefix("---").map_or(footer, str::trim_start)
}

pub(crate) fn callback_body(callback: &OrchestrateCallback) -> Option<String> {
    let text = match callback.report() {
        Some(report) => report.trim().to_owned(),
        None => callback
            .request_summary()
            .unwrap_or_else(|| callback.body.trim().to_owned()),
    };
    (!text.is_empty()).then_some(text)
}

fn settled(key: &str, lines: Vec<String>, cx: &App) -> impl gpui::IntoElement {
    let theme = cx.theme();
    let mut lines = lines.into_iter();
    let first = lines.next().unwrap_or_default();
    kids!(
        v_flex()
            .dbg(format!("callback-card-settled-{key}"))
            .w_full()
            .gap_1(),
        kids!(
            h_flex().gap_2().items_center(),
            Icon::new(IconName::Check)
                .size(px(14.))
                .text_color(theme.muted_foreground),
            crate::typography::body(first, false, cx)
        ),
        ..lines.map(|line| div().pl_6().text_secondary(false, cx).child(line))
    )
}

fn question_form(
    key: &str,
    form: QuestionForm,
    motion: &crate::motion::owned::Owned,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let QuestionForm {
        questions,
        index,
        selections,
        input,
        enabled,
        act,
    } = form;
    let total = questions.len();
    let index = index.min(total.saturating_sub(1));
    let Some(question) = questions.get(index) else {
        return crate::empty();
    };
    let multi = question.multi_select;
    let title = if question.header.trim().is_empty() {
        tr_s!("userinput.async_header")
    } else {
        question.header.clone()
    };
    let nav = |id: &str, icon: IconName, delta: isize, disabled: bool, tooltip| {
        let act = act.clone();
        Button::new(ss!("{id}-{key}"))
            .motion(motion)
            .ghost_xs()
            .icon(icon)
            .disabled(disabled)
            .tooltip(tooltip)
            .on_click(move |_, window, cx| act(QuestionAction::Go(delta), window, cx))
    };
    let strip = kids!(h_flex()
        .w_full()
        .gap_2()
        .items_center(), div().grow_min().text_title(cx).child(fade_text(title)), if question.optional => div()
                    .flex_none()
                    .text_secondary(false, cx)
                    .child(tr!("userinput.optional")))
        .when(total > 1, |strip| {
            kids!(strip, nav(
                    "callback-question-prev",
                    IconName::ChevronLeft,
                    -1,
                    index == 0,
                    tr!("userinput.previous"),
                ), div().flex_none().text_secondary(false, cx).child(tr!(
                    "userinput.question_count",
                    index = index + 1,
                    total = total
                )), nav(
                    "callback-question-next",
                    IconName::ChevronRight,
                    1,
                    index + 1 >= total,
                    tr!("userinput.next_question"),
                ))
        });

    let selected = selections.get(&question.id).cloned().unwrap_or_default();
    let mut options = v_flex()
        .id(ss!("callback-question-options-{key}"))
        .role(Role::ListBox)
        .aria_label(question.question.clone())
        .w_full()
        .gap_1();
    for (option_index, option) in question.options.iter().enumerate() {
        let chosen = selected.iter().any(|label| label == &option.label);
        let label = option.label.clone();
        let act = act.clone();
        options = options.child(
            question_option_row(
                ss!("callback-question-option-{key}-{option_index}"),
                false,
                chosen,
                multi,
                if chosen {
                    theme.primary
                } else {
                    theme.muted_foreground
                },
                if chosen { 1. } else { 0. },
                None,
                option,
                cx,
            )
            .dbg(format!("callback-card-option-{key}-{option_index}"))
            .when(chosen, |row| row.bg(theme.list_active))
            .when(enabled, |row| {
                row.cursor_pointer().on_click(move |_, window, cx| {
                    act(QuestionAction::Choose(label.clone()), window, cx)
                })
            }),
        );
    }

    let typed = !input.read(cx).value().trim().is_empty();
    let skips = question.optional && !typed;
    let send = {
        let act = act.clone();
        Button::new(ss!("callback-question-send-{key}"))
            .motion(motion)
            .ghost_xs()
            .icon(IconName::ArrowUp)
            .disabled(!enabled || (!typed && !skips))
            .tooltip(question_send_tooltip(skips))
            .dbg(format!("callback-card-send-{key}"))
            .on_click(move |_, window, cx| act(QuestionAction::SendTyped, window, cx))
    };
    let typed_answer = question_custom_box(
        Textarea::new(&input)
            .placeholder(tr!("userinput.custom_placeholder"))
            .appearance(false)
            .disabled(!enabled),
        send,
        cx,
    )
    .dbg(format!("callback-card-answer-{key}"));

    let confirm = (multi && crate::composer::model::user_input_answered(question, &selections))
        .then(|| {
            let last = crate::composer::model::user_input_all_answered(&questions, &selections);
            Button::new(ss!("callback-question-confirm-{key}"))
                .motion(motion)
                .primary()
                .chip()
                .disabled(!enabled)
                .label(if last {
                    tr!("userinput.done")
                } else {
                    tr!("userinput.next_question")
                })
                .dbg(format!("callback-card-confirm-{key}"))
                .on_click(move |_, window, cx| act(QuestionAction::Confirm, window, cx))
        });
    let footer = kids!(
        h_flex().w_full().items_center(),
        div()
            .grow_min()
            .text_secondary(false, cx)
            .child_if(multi, || tr!("userinput.multi_hint")),
        ..confirm
    );

    kids!(v_flex()
        .dbg(format!("callback-card-question-{key}"))
        .w_full()
        .gap(theme.tokens.spacing.sm), strip, crate::typography::body(
            question.question.clone(),
            false,
            cx,
        ), if !question.options.is_empty() => options, typed_answer, footer)
    .into_any_element()
}

pub(crate) fn settled_lines(
    answer: &agent::ChildRequestAnswer,
    callback: &OrchestrateCallback,
) -> Vec<String> {
    match answer {
        agent::ChildRequestAnswer::Approval { decision, label } => vec![match decision {
            agent::ApprovalDecision::Option(id) => {
                ts!("answered", answer = label.as_deref().unwrap_or(id))
            }
            agent::ApprovalDecision::Cancel => {
                ts!("cancelled")
            }
            agent::ApprovalDecision::Feedback(text) => {
                ts!("declined", feedback = text)
            }
        }],
        agent::ChildRequestAnswer::Input { answers } if answers.is_empty() => {
            vec![ts!("unanswered")]
        }
        agent::ChildRequestAnswer::Input { answers } => {
            let questions = callback.questions().unwrap_or_default();
            let value = |value: &serde_json::Value| {
                let words = match value {
                    serde_json::Value::String(text) => text.clone(),
                    serde_json::Value::Array(items) => items
                        .iter()
                        .map(|item| match item {
                            serde_json::Value::String(text) => text.clone(),
                            other => other.to_string(),
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                    other => other.to_string(),
                };
                if words.trim().is_empty() {
                    ts!("skipped")
                } else {
                    one_line(&words)
                }
            };
            let asked = questions.iter().filter_map(|question| {
                let answer = answers.get(&question.id)?;
                let name = if question.header.trim().is_empty() {
                    question.question.trim()
                } else {
                    question.header.trim()
                };
                Some(format!("{}: {}", one_line(name), value(answer)))
            });
            let rest = answers
                .iter()
                .filter(|(id, _)| !questions.iter().any(|question| &question.id == *id))
                .map(|(id, answer)| format!("{}: {}", one_line(id), value(answer)));
            std::iter::once(ts!("answered_plain"))
                .chain(asked)
                .chain(rest)
                .collect()
        }
    }
}

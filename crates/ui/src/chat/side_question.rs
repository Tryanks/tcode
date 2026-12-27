use super::*;
use std::collections::HashMap;

use gpui::{Role, WeakEntity};
use tcode_core::quote::QuoteSource;

use crate::conversation_ui::SideTarget;
use crate::markdown::{MarkdownState, MarkdownView, QuoteOpened};
use crate::material::StatusTone;
use crate::motion::expand::Origins;
use crate::store::{SideQuestion, SideQuestionState};
use crate::widgets::input::{InputEvent, Textarea, TextareaState};
use crate::widgets::menu::CopyText;
use crate::widgets::spinner::Spinner;

pub(super) const COMPOSER_ORIGIN: &str = "side-question-composer";
const SHEET_WIDTH: f32 = 360.;
const SHEET_BODY_HEIGHT: f32 = 420.;
const QUOTE_LINES: usize = 6;

pub(super) struct SideDraft {
    quote: (QuoteSource, String),
    pub(super) input: Entity<TextareaState>,
    _events: Subscription,
}

struct SideShown {
    question: Entity<MarkdownState>,
    answer: Option<Entity<MarkdownState>>,
    _quotes: Vec<Subscription>,
}

pub(super) struct SideQuestions {
    pub(super) draft: Option<SideDraft>,
    shown: HashMap<u64, SideShown>,
    sheet_open: bool,
    hover: crate::motion::ListHover,
}

impl Default for SideQuestions {
    fn default() -> Self {
        Self {
            draft: None,
            shown: HashMap::new(),
            sheet_open: false,
            hover: crate::motion::ListHover::new(crate::material::HOVER),
        }
    }
}

#[derive(Clone)]
pub(super) struct Place {
    pub(super) chat: WeakEntity<ChatView>,
    pub(super) store: Entity<WorkspaceStore>,
    pub(super) lead: String,
    pub(super) touch: bool,
    pub(super) hover: crate::motion::ListHover,
}

impl Place {
    fn act(
        &self,
        act: impl Fn(&mut ChatView, &mut Window, &mut Context<ChatView>) + 'static,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        let chat = self.chat.clone();
        move |_, window, cx| {
            cx.stop_propagation();
            let _ = chat.update(cx, |chat, cx| act(chat, window, cx));
        }
    }
}

impl ChatView {
    pub(super) fn side_question_place(&self, cx: &mut Context<Self>) -> Option<Place> {
        Some(Place {
            chat: cx.entity().downgrade(),
            store: self.workspace_store.clone(),
            lead: self.session_id.clone()?,
            touch: self.window_state.read(cx).compact,
            hover: self.side_questions.hover.clone(),
        })
    }

    fn side_questions_in_sheet(&self, cx: &App) -> bool {
        self.is_side() || self.window_state.read(cx).compact
    }

    fn side_question_target(&self, cx: &App) -> Option<SideTarget> {
        let lead = self.session_id.as_deref()?;
        self.workspace_store
            .read(cx)
            .side_target_for(lead)
            .filter(|target| matches!(target, SideTarget::Question(_) | SideTarget::NewQuestion))
    }

    fn show_side_target(
        &mut self,
        target: SideTarget,
        origin: Option<SharedString>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lead) = self.session_id.clone() else {
            return;
        };
        if self.side_questions_in_sheet(cx) {
            self.workspace_store.update(cx, |store, cx| {
                store.set_side_target(&lead, Some(target), cx)
            });
            self.side_questions.sheet_open = true;
            cx.notify();
            return;
        }
        self.side_questions.sheet_open = false;
        if self.panel_lies_over(cx) {
            self.workspace_store
                .update(cx, |store, cx| store.close_right_panel_for(Some(&lead), cx));
        }
        self.open_side_target(target, origin, window, cx);
        if focus || !self.body.fits_side() {
            self.focus_side(window, cx);
        }
    }

    pub(crate) fn show_side_question(
        &mut self,
        id: u64,
        origin: Option<SharedString>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_side_target(SideTarget::Question(id), origin, focus, window, cx);
    }

    pub(super) fn show_asked_side_question(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_side_question(id, Some(COMPOSER_ORIGIN.into()), false, window, cx);
    }

    pub(super) fn show_latest_side_question(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let latest = self
            .workspace_store
            .read(cx)
            .side_questions_for(self.session_id.as_deref())
            .last()
            .map(|asked| asked.id);
        if let Some(id) = latest {
            self.show_side_question(id, Some(COMPOSER_ORIGIN.into()), true, window, cx);
        }
    }

    fn take_selected_quote(&mut self, cx: &mut Context<Self>) -> Option<(QuoteSource, String)> {
        let quote = self.timeline.read(cx).selected_quote(cx)?;
        self.timeline
            .update(cx, |timeline, cx| timeline.clear_selection(cx));
        Some(quote)
    }

    pub(super) fn offer_selected_quote(&mut self, cx: &mut Context<Self>) {
        let timeline = self.timeline.read(cx);
        let quote = timeline
            .quotable(cx)
            .then(|| timeline.selected_quote(cx))
            .flatten();
        self.composer.update(cx, |composer, cx| {
            let quote = quote.as_ref().map(|(source, text)| (source, text.as_str()));
            composer.offer_quote(quote, cx)
        });
    }

    pub(super) fn quote_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((source, text)) = self.take_selected_quote(cx) {
            self.composer.update(cx, |composer, cx| {
                composer.insert_quote(&source, &text, window, cx)
            });
        }
    }

    pub(super) fn ask_about_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(quote) = self.take_selected_quote(cx) {
            self.ask_about(quote, window, cx);
        }
    }

    fn ask_about(
        &mut self,
        quote: (QuoteSource, String),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .input_action(gpui::TextInputAction::Enter)
                .auto_grow(2, 8)
                .submit_on_enter(true)
        });
        let events =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { shift: false, .. } => this.send_side_draft(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            );
        self.side_questions.draft = Some(SideDraft {
            quote,
            input: input.clone(),
            _events: events,
        });
        self.show_side_target(SideTarget::NewQuestion, None, true, window, cx);
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn send_side_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lead) = self.session_id.clone() else {
            return;
        };
        let Some(draft) = &self.side_questions.draft else {
            return;
        };
        let typed = draft.input.read(cx).value().trim().to_owned();
        if typed.is_empty() {
            return;
        }
        let (source, text) = &draft.quote;
        let question = format!("{}\n\n{typed}", tcode_core::quote::link(text, source));
        let id = self
            .workspace_store
            .update(cx, |store, cx| store.ask_side_question(lead, question, cx));
        self.side_questions.draft = None;
        self.show_side_question(id, None, true, window, cx);
    }

    fn ask_side_question_again(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lead) = self.session_id.clone() else {
            return;
        };
        let again = self.workspace_store.update(cx, |store, cx| {
            let question = store.side_question(&lead, id)?.question.clone();
            let again = store.ask_side_question(lead.clone(), question, cx);
            store.remove_side_question(&lead, id, cx);
            Some(again)
        });
        if let Some(again) = again {
            self.show_side_question(again, None, true, window, cx);
        }
    }

    fn back_from_side_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side_questions_in_sheet(cx) {
            self.leave_side_sheet_target(cx);
        } else {
            self.close_side(window, cx);
        }
    }

    fn leave_side_sheet_target(&mut self, cx: &mut Context<Self>) {
        self.side_questions.draft = None;
        if let Some(lead) = self.session_id.clone()
            && self.side_question_target(cx).is_some()
        {
            self.workspace_store
                .update(cx, |store, cx| store.set_side_target(&lead, None, cx));
        }
        cx.notify();
    }

    fn set_side_sheet_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.side_questions.sheet_open == open {
            return;
        }
        self.side_questions.sheet_open = open;
        if !open && self.side_questions_in_sheet(cx) {
            self.leave_side_sheet_target(cx);
        }
        cx.notify();
    }

    pub(super) fn forget_side_questions(&mut self) {
        self.side_questions = SideQuestions::default();
    }

    pub(super) fn sync_side_question_views(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self
            .side_question_target(cx)
            .into_iter()
            .chain(self.side_targets().cloned())
            .filter_map(|target| match target {
                SideTarget::Question(id) => Some(id),
                SideTarget::Thread(_) | SideTarget::NewQuestion | SideTarget::Terminal(_) => None,
            })
            .collect();
        self.side_questions.shown.retain(|id, _| ids.contains(id));
        let Some(lead) = self.session_id.clone() else {
            return;
        };
        for id in ids {
            let Some(asked) = self
                .workspace_store
                .read(cx)
                .side_question(&lead, id)
                .cloned()
            else {
                self.side_questions.shown.remove(&id);
                continue;
            };
            let answer = match &asked.state {
                SideQuestionState::Answered { answer, .. } => answer.clone(),
                _ => None,
            };
            let needs_answer = self
                .side_questions
                .shown
                .get(&id)
                .is_none_or(|shown| shown.answer.is_none() && answer.is_some());
            if !needs_answer {
                continue;
            }
            let mut quotes = Vec::new();
            let mut markdown = |text: &str, cx: &mut Context<Self>| {
                let state = cx.new(|cx| MarkdownState::new(text, cx));
                quotes.push(cx.subscribe(&state, |this, _, opened: &QuoteOpened, cx| {
                    this.locate_quote(opened, cx);
                }));
                state
            };
            let question = markdown(
                &crate::chat::model::plain_text_as_markdown(&asked.question),
                cx,
            );
            let answer = answer.map(|answer| markdown(&answer, cx));
            self.side_questions.shown.insert(
                id,
                SideShown {
                    question,
                    answer,
                    _quotes: quotes,
                },
            );
        }
    }

    pub(super) fn locate_quote(&mut self, opened: &QuoteOpened, cx: &mut Context<Self>) {
        if self.side_questions.sheet_open && self.window_state.read(cx).compact {
            self.side_questions.sheet_open = false;
        }
        let opened = opened.clone();
        self.timeline.update(cx, |timeline, cx| {
            timeline.locate_quote(opened.source, opened.text, cx)
        });
        cx.notify();
    }

    pub(super) fn render_side_question_panel(
        &self,
        target: &SideTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(place) = self.side_question_place(cx) else {
            return crate::empty();
        };
        let header = kids!(
            crate::material::bar(
                "side-question-header",
                crate::material::Bar::Toolbar,
                false,
                cx
            )
            .dbg("side-question-header")
            .items_center(),
            Icon::new(IconName::MessageCircleQuestionMark)
                .small()
                .muted_fg(cx),
            div()
                .grow_clip()
                .text_body(false, cx)
                .child(fade_text(tr!("side_question.title"))),
            Button::new("side-question-close")
                .motion(&self.motion)
                .dbg("side-question-close")
                .ghost_xs()
                .icon_aria_tip(IconName::Close, tr!("side_question.close"))
                .on_click(place.act(|chat, window, cx| chat.close_side(window, cx)))
        );
        let body = self.side_question_body(&place, target, window, cx);
        let panel: ElementId = match target {
            SideTarget::Question(id) => ("side-question", *id as usize).into(),
            SideTarget::Thread(_) | SideTarget::NewQuestion | SideTarget::Terminal(_) => {
                "side-question-new".into()
            }
        };
        v_flex()
            .id(panel)
            .size_full()
            .track_focus(&self.side.panel_focus)
            .dbg("side-question-panel")
            .child(header)
            .child(
                div()
                    .id("side-question-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .w_full()
                            .px(cx.theme().tokens.spacing.md)
                            .pb(cx.theme().tokens.spacing.md)
                            .child(body),
                    ),
            )
            .into_any_element()
    }

    fn side_question_body(
        &self,
        place: &Place,
        target: &SideTarget,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        match target {
            SideTarget::NewQuestion => match &self.side_questions.draft {
                Some(draft) => editor(place, draft, &self.motion, cx),
                None => crate::empty(),
            },
            SideTarget::Question(id) => {
                let store = place.store.read(cx);
                let Some(asked) = store.side_question(&place.lead, *id).cloned() else {
                    return crate::empty();
                };
                let harness = store.harness_name_for(Some(&place.lead), cx);
                detail(
                    place,
                    &asked,
                    self.side_questions.shown.get(id),
                    &harness,
                    &self.motion,
                    window,
                    cx,
                )
            }
            SideTarget::Thread(_) | SideTarget::Terminal(_) => crate::empty(),
        }
    }

    pub(super) fn render_side_questions_pill(
        &self,
        count: usize,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let place = self.side_question_place(cx)?;
        let label: SharedString = tr_s!("side_question.pill", count = count).into();
        let pill = self
            .header_pill("side-questions-pill")
            .text_body(false, cx)
            .aria_label(label.clone())
            .child(kids!(
                h_flex().gap_1p5().items_center(),
                Icon::new(IconName::MessageCircleQuestionMark)
                    .small()
                    .muted_fg(cx),
                fade_text(label)
            ));
        let view = place.chat.clone();
        let motion = self.motion.clone();
        Some(
            crate::widgets::Popover::new("side-questions-sheet")
                .anchor(gpui::Anchor::BottomLeft)
                .open(self.side_questions.sheet_open)
                .on_open_change(move |open, _, cx| {
                    let (view, open) = (view.clone(), *open);
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |chat, cx| chat.set_side_sheet_open(open, cx));
                    });
                })
                .trigger_with(move |_, _, _, _| pill.into_any_element())
                .bottom_sheet_if(compact, tr!("side_question.title"))
                .content(move |_, window, cx| {
                    let Some(chat) = place.chat.upgrade() else {
                        return crate::empty();
                    };
                    let target = {
                        let chat = chat.read(cx);
                        chat.side_question_target(cx)
                            .filter(|_| chat.side_questions_in_sheet(cx))
                    };
                    let body = match &target {
                        Some(target) => {
                            let back = Button::new("side-question-sheet-back")
                                .motion(&motion)
                                .dbg("side-question-sheet-back")
                                .ghost_xs()
                                .touch(place.touch)
                                .icon(IconName::ArrowLeft)
                                .label(tr!("side_question.all"))
                                .on_click(place.act(|chat, window, cx| {
                                    chat.back_from_side_question(window, cx)
                                }));
                            let shown = chat.update(cx, |chat, cx| {
                                chat.side_question_body(&place, target, window, cx)
                            });
                            kids!(
                                v_flex().w_full().gap_2(),
                                h_flex().w_full().child(back),
                                shown
                            )
                            .into_any_element()
                        }
                        None => {
                            let rows = place
                                .store
                                .read(cx)
                                .side_questions_for(Some(&place.lead))
                                .to_vec();
                            list(&place, &rows, None, "sheet", &motion, window, cx)
                        }
                    };
                    div()
                        .id("side-questions-sheet-body")
                        .w_full()
                        .when(!place.touch, |sheet| sheet.w(px(SHEET_WIDTH)))
                        .max_h(px(SHEET_BODY_HEIGHT))
                        .overflow_y_scrollbar()
                        .child(body)
                        .into_any_element()
                })
                .into_any_element(),
        )
    }
}

fn remove_button(place: &Place, id: u64, motion: &crate::motion::owned::Owned) -> Button {
    let (store, lead) = (place.store.clone(), place.lead.clone());
    Button::new(("side-question-remove", id as usize))
        .motion(motion)
        .dbg("side-question-remove")
        .ghost_xs()
        .touch(place.touch)
        .icon_aria_tip(IconName::Close, tr!("side_question.remove"))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            store.update(cx, |store, cx| store.remove_side_question(&lead, id, cx));
        })
}

fn status(state: &SideQuestionState, cx: &App) -> AnyElement {
    let dot = |tone: Option<StatusTone>| {
        crate::material::status_dot(tone.map_or(cx.theme().muted_foreground, |tone| tone.solid(cx)))
            .into_any_element()
    };
    match state {
        SideQuestionState::Asking => Spinner::new()
            .color(StatusTone::Info.foreground(cx))
            .into_any_element(),
        SideQuestionState::Answered {
            answer: Some(_), ..
        } => dot(Some(StatusTone::Success)),
        SideQuestionState::Answered { answer: None, .. } | SideQuestionState::Unanswered => {
            dot(None)
        }
        SideQuestionState::Failed(_) => dot(Some(StatusTone::Danger)),
    }
}

pub(super) fn label(asked: &SideQuestion) -> String {
    crate::chat::model::one_line(&tcode_core::mention::strip_mentions(&asked.question))
}

pub(super) fn list(
    place: &Place,
    rows: &[SideQuestion],
    origins: Option<&Origins>,
    key: &str,
    motion: &crate::motion::owned::Owned,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let radius = crate::material::radius_card(cx);
    let settled = rows.iter().filter(|asked| asked.state.settled()).count();
    let rows = rows.iter().rev().map(|asked| {
        let id = asked.id;
        let label = label(asked);
        let origin: SharedString = format!("side-question-{key}-{id}").into();
        let open = origin.clone();
        let reveal = place.hover.reveal(&origin, window, cx);
        let row = kids!(
            crate::material::accessible_clickable(
                h_flex(),
                origin.clone(),
                Role::Button,
                label.clone(),
                cx,
            )
            .dbg("side-question-row")
            .relative()
            .full_min()
            .gap_2()
            .px_1()
            .py_1()
            .items_center()
            .rounded(radius)
            .cursor_pointer()
            .on_click(place.act(move |chat, window, cx| {
                chat.show_side_question(id, Some(open.clone()), true, window, cx)
            })),
            crate::material::row_hover(radius, cx),
            place.hover.hitbox(origin.clone()),
            div()
                .flex_none()
                .w(px(14.))
                .flex()
                .justify_center()
                .child(status(&asked.state, cx)),
            div()
                .flex()
                .grow_min()
                .text_body(place.touch, cx)
                .child(fade_flex(label)),
            if asked.state.settled() => div()
                .flex_none()
                .when(!place.touch, |remove| remove.opacity(reveal))
                .child(remove_button(place, id, motion))
        );
        match origins {
            Some(origins) => origins.mark(origin, radius, row),
            None => row.into_any_element(),
        }
    });
    let clear = (settled > 1).then(|| {
        let (store, lead) = (place.store.clone(), place.lead.clone());
        h_flex().w_full().justify_end().child(
            Button::new(SharedString::from(format!("side-questions-clear-{key}")))
                .motion(motion)
                .dbg("side-questions-clear")
                .ghost_xs()
                .touch(place.touch)
                .label(tr!("side_question.clear_settled"))
                .text_color(cx.theme().muted_foreground)
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| {
                        store.clear_settled_side_questions(&lead, cx)
                    });
                }),
        )
    });
    v_flex()
        .w_full()
        .children(rows)
        .children(clear)
        .into_any_element()
}

fn editor(
    place: &Place,
    draft: &SideDraft,
    motion: &crate::motion::owned::Owned,
    cx: &mut App,
) -> AnyElement {
    let typed = !draft.input.read(cx).value().trim().is_empty();
    let send = Button::new("side-question-send")
        .motion(motion)
        .dbg("side-question-send")
        .ghost_xs()
        .touch(place.touch)
        .icon(IconName::ArrowUp)
        .disabled(!typed)
        .tooltip(tr!("side_question.ask"))
        .on_click(place.act(|chat, window, cx| chat.send_side_draft(window, cx)));
    let opened = QuoteOpened {
        source: draft.quote.0.clone(),
        text: draft.quote.1.clone(),
    };
    let passage = div()
        .id("side-question-quote")
        .dbg("side-question-quote")
        .w_full()
        .pl_2()
        .border_l_2()
        .border_color(cx.theme().border)
        .text_secondary(place.touch, cx)
        .muted_fg(cx)
        .line_clamp(QUOTE_LINES)
        .cursor_pointer()
        .child(draft.quote.1.clone())
        .on_click(place.act(move |chat, _, cx| chat.locate_quote(&opened, cx)));
    kids!(
        v_flex().w_full().gap_2().pt_1(),
        passage,
        crate::composer::question_custom_box(
            Textarea::new(&draft.input)
                .placeholder(tr!("side_question.placeholder"))
                .appearance(false),
            send,
            cx,
        )
        .dbg("side-question-input")
    )
    .into_any_element()
}

fn detail(
    place: &Place,
    asked: &SideQuestion,
    shown: Option<&SideShown>,
    harness: &str,
    motion: &crate::motion::owned::Owned,
    _: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let touch = place.touch;
    let id = asked.id;
    let muted = cx.theme().muted_foreground;
    let image_host = place.store.read(cx).image_host();
    let markdown = |state: &Entity<MarkdownState>| {
        MarkdownView::new(state)
            .compact_headings(true)
            .selectable(true)
            .image_host(image_host)
    };
    let question = shown.map(|shown| {
        div()
            .dbg("side-question-asked")
            .w_full()
            .text_body(touch, cx)
            .font_medium()
            .child(markdown(&shown.question))
    });
    let notice =
        |text: String, cx: &App| crate::typography::secondary(text, touch, cx).into_any_element();
    let (answer, instructions): (AnyElement, Option<&str>) = match &asked.state {
        SideQuestionState::Asking => (
            kids!(
                h_flex().gap_1p5().items_center().text_secondary(touch, cx),
                Spinner::new().color(muted),
                tr!("side_question.asking")
            )
            .into_any_element(),
            None,
        ),
        SideQuestionState::Answered {
            answer: Some(text),
            instructions,
        } => {
            let text = text.clone();
            let answer = div()
                .id(("side-question-answer", id as usize))
                .dbg("side-question-answer")
                .w_full()
                .text_body(touch, cx)
                .children(shown.and_then(|shown| shown.answer.as_ref()).map(markdown))
                .context_menu(move |menu, _, _| {
                    menu.menu(tr_s!("chat.copy_text"), CopyText(text.clone()))
                });
            (answer.into_any_element(), instructions.as_deref())
        }
        SideQuestionState::Answered {
            answer: None,
            instructions,
        } => (
            notice(tr_s!("side_question.no_answer", harness = harness), cx),
            instructions.as_deref(),
        ),
        SideQuestionState::Unanswered => (
            notice(tr_s!("side_question.unanswered", harness = harness), cx),
            None,
        ),
        SideQuestionState::Failed(reason) => (
            kids!(
                v_flex().w_full().gap_1p5().items_start(),
                crate::typography::secondary(
                    tr!("side_question.failed", reason = reason.as_str()),
                    touch,
                    cx,
                )
                .text_color(cx.theme().danger_foreground),
                Button::new(("side-question-again", id as usize))
                    .motion(motion)
                    .dbg("side-question-again")
                    .outline()
                    .chip()
                    .touch(touch)
                    .label(tr!("side_question.ask_again"))
                    .on_click(place.act(move |chat, window, cx| {
                        chat.ask_side_question_again(id, window, cx)
                    }))
            )
            .into_any_element(),
            None,
        ),
    };
    let instructions = instructions.map(|instructions| {
        div()
            .w_full()
            .text_secondary(touch, cx)
            .text_color(muted)
            .child(tr!(
                "side_question.instructions",
                instructions = instructions
            ))
    });
    kids!(
        v_flex().w_full().gap_2().pt_1(),
        ..question,
        answer,
        ..instructions
    )
    .into_any_element()
}

use super::super::*;
use crate::markdown::{MarkdownState, MarkdownView};

const ANSWER_MAX_HEIGHT: f32 = 240.;

#[derive(Clone, PartialEq)]
pub(in super::super) struct SideQuestion {
    id: u64,
    question: String,
    state: SideState,
}

#[derive(Clone, PartialEq)]
enum SideState {
    Asking,
    Answered {
        answer: Option<(String, Entity<MarkdownState>)>,
        instructions: Option<String>,
    },
    Unanswered,
    Failed(String),
}

impl Composer {
    pub(in super::super) fn ask_side_question(&mut self, question: String, cx: &mut Context<Self>) {
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        self.next_side_question = self.next_side_question.wrapping_add(1);
        let id = self.next_side_question;
        self.side_questions
            .entry(session_id.clone())
            .or_default()
            .push(SideQuestion {
                id,
                question: question.clone(),
                state: SideState::Asking,
            });
        let asked = self.workspace_store.update(cx, |store, cx| {
            store.ask_side_question_for(session_id.clone(), question, cx)
        });
        cx.spawn(async move |this, cx| {
            let result = asked.await;
            let _ = this.update(cx, |this, cx| {
                let state = match result {
                    Ok(agent::SideAnswer { text, instructions }) => SideState::Answered {
                        answer: text.map(|text| {
                            let markdown = cx.new(|cx| MarkdownState::new(&text, cx));
                            (text, markdown)
                        }),
                        instructions,
                    },
                    Err(error) if error.code == "side_question_unanswered" => SideState::Unanswered,
                    Err(error) => SideState::Failed(error.message),
                };
                if let Some(asked) = this
                    .side_questions
                    .get_mut(&session_id)
                    .and_then(|questions| questions.iter_mut().find(|asked| asked.id == id))
                {
                    asked.state = state;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn dismiss_side_question(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(session_id) = self.session_id.as_deref() else {
            return;
        };
        if let Some(questions) = self.side_questions.get_mut(session_id) {
            questions.retain(|asked| asked.id != id);
            if questions.is_empty() {
                self.side_questions.remove(session_id);
            }
        }
        cx.notify();
    }

    pub(in super::super) fn render_side_questions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let questions = self
            .session_id
            .as_deref()
            .and_then(|session_id| self.side_questions.get(session_id))
            .cloned()
            .unwrap_or_default();
        let harness = self
            .workspace_store
            .read(cx)
            .harness_name_for(self.session_id.as_deref(), cx);
        questions
            .into_iter()
            .filter_map(|asked| {
                let key = self.motion_key(format!("side-question-{}", asked.id));
                let shown = self.motion.shown(key, Some(asked), window, cx)?;
                let card = self.render_side_question(&shown.value, &harness, cx);
                Some(column_fold(&shown, card))
            })
            .collect()
    }

    fn render_side_question(
        &self,
        asked: &SideQuestion,
        harness: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let touch = self.compact;
        let id = asked.id;
        let muted = cx.theme().muted_foreground;
        let settled = asked.state != SideState::Asking;
        let header = kids!(
            h_flex()
                .w_full()
                .gap_1()
                .items_center()
                .text_secondary(touch, cx),
            Icon::new(IconName::MessageSquare).xsmall().text_color(muted),
            fade_flex(format!("/btw {}", asked.question)),
            if settled => Button::new(("side-question-dismiss", id))
                .motion(&self.button_motion())
                .dbg("side-question-dismiss")
                .ghost_xs()
                .touch(touch)
                .icon(IconName::Close)
                .tooltip(tr!("composer.side_question_dismiss"))
                .on_click(cx.listener(move |this, _, _, cx| this.dismiss_side_question(id, cx)))
        );
        let notice = |text: String, cx: &App| {
            crate::typography::secondary(text, touch, cx).into_any_element()
        };
        let (body, copy, instructions): (AnyElement, Option<String>, Option<String>) =
            match &asked.state {
                SideState::Asking => (
                    kids!(
                        h_flex().gap_1().items_center().text_secondary(touch, cx),
                        Spinner::new().color(muted),
                        tr!("composer.side_question_asking")
                    )
                    .into_any_element(),
                    None,
                    None,
                ),
                SideState::Answered {
                    answer: Some((text, markdown)),
                    instructions,
                } => (
                    div()
                        .id(("side-question-answer", id))
                        .w_full()
                        .max_h(px(ANSWER_MAX_HEIGHT))
                        .overflow_y_scroll_area()
                        .text_body(touch, cx)
                        .child(
                            MarkdownView::new(markdown)
                                .compact_headings(true)
                                .selectable(true),
                        )
                        .into_any_element(),
                    Some(text.clone()),
                    instructions.clone(),
                ),
                SideState::Answered {
                    answer: None,
                    instructions,
                } => (
                    notice(
                        tr_s!("composer.side_question_no_answer", harness = harness),
                        cx,
                    ),
                    None,
                    instructions.clone(),
                ),
                SideState::Unanswered => (
                    notice(
                        tr_s!("composer.side_question_unanswered", harness = harness),
                        cx,
                    ),
                    None,
                    None,
                ),
                SideState::Failed(reason) => (
                    crate::typography::secondary(
                        tr!("composer.side_question_failed", reason = reason.as_str()),
                        touch,
                        cx,
                    )
                    .text_color(cx.theme().danger_foreground)
                    .into_any_element(),
                    None,
                    None,
                ),
            };
        let instructions = instructions.map(|instructions| {
            div()
                .w_full()
                .text_secondary(touch, cx)
                .text_color(muted)
                .child(tr!(
                    "composer.side_question_instructions",
                    instructions = instructions.as_str()
                ))
        });
        let card = kids!(
            v_flex()
                .id(("side-question", id))
                .dbg("side-question")
                .w_full()
                .px_1()
                .gap_0p5(),
            header,
            body,
            ..instructions
        );
        match copy {
            Some(text) => card
                .context_menu(move |menu, _, _| {
                    menu.menu(tr_s!("chat.copy_text"), CopyText(text.clone()))
                })
                .into_any_element(),
            None => card.into_any_element(),
        }
    }
}

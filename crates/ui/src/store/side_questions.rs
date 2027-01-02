use crate::session::ModelCx;

use super::WorkspaceStore;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SideQuestion {
    pub id: u64,
    pub question: String,
    pub state: SideQuestionState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SideQuestionState {
    Asking,
    Answered {
        answer: Option<String>,
        instructions: Option<String>,
    },
    Unanswered,
    Failed(String),
}

impl SideQuestionState {
    pub(crate) fn settled(&self) -> bool {
        *self != Self::Asking
    }
}

impl WorkspaceStore {
    pub(crate) fn side_questions_for(&self, session_id: Option<&str>) -> &[SideQuestion] {
        session_id
            .and_then(|session_id| self.side_questions.get(session_id))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub(crate) fn side_question(&self, session_id: &str, id: u64) -> Option<&SideQuestion> {
        self.side_questions
            .get(session_id)?
            .iter()
            .find(|asked| asked.id == id)
    }

    pub(crate) fn ask_side_question(
        &mut self,
        session_id: String,
        question: String,
        cx: &mut ModelCx<Self>,
    ) -> u64 {
        self.next_side_question += 1;
        let id = self.next_side_question;
        self.side_questions
            .entry(session_id.clone())
            .or_default()
            .push(SideQuestion {
                id,
                question: question.clone(),
                state: SideQuestionState::Asking,
            });
        let asked = self.ask_side_question_for(session_id.clone(), question, cx);
        cx.spawn(async move |this, cx| {
            let state = match asked.await {
                Ok(agent::SideAnswer { text, instructions }) => SideQuestionState::Answered {
                    answer: text,
                    instructions,
                },
                Err(error) if error.code == "side_question_unanswered" => {
                    SideQuestionState::Unanswered
                }
                Err(error) => SideQuestionState::Failed(error.message),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(asked) = this
                    .side_questions
                    .get_mut(&session_id)
                    .and_then(|questions| questions.iter_mut().find(|asked| asked.id == id))
                {
                    asked.state = state;
                    cx.changed();
                }
            });
        })
        .detach();
        cx.changed();
        id
    }

    pub(crate) fn remove_side_question(
        &mut self,
        session_id: &str,
        id: u64,
        cx: &mut ModelCx<Self>,
    ) {
        self.retain_side_questions(session_id, |asked| asked.id != id, cx);
    }

    pub(crate) fn clear_settled_side_questions(
        &mut self,
        session_id: &str,
        cx: &mut ModelCx<Self>,
    ) {
        self.retain_side_questions(session_id, |asked| !asked.state.settled(), cx);
    }

    fn retain_side_questions(
        &mut self,
        session_id: &str,
        keep: impl Fn(&SideQuestion) -> bool,
        cx: &mut ModelCx<Self>,
    ) {
        let Some(questions) = self.side_questions.get_mut(session_id) else {
            return;
        };
        questions.retain(keep);
        if questions.is_empty() {
            self.side_questions.remove(session_id);
        }
        let shown = self.side_target_for(session_id);
        if let Some(crate::conversation_ui::SideTarget::Question(id)) = shown
            && self.side_question(session_id, id).is_none()
        {
            self.set_side_target(session_id, None, cx);
        }
        cx.changed();
    }
}

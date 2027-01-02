use crate::ui_prelude::*;
use std::path::Path;

use crate::scene::Decorate as _;
use agent::{AskedQuestion, ToolFamily};

use super::window::{Argument, Chip, Header, Verb};
use super::{Call, ToolCtx, ToolView, copy_pairs};
use crate::chat::model::one_line;

pub(in crate::chat) fn tool_call<'a>(call: &Call<'a>) -> Option<Box<dyn ToolView + 'a>> {
    let Some(ToolFamily::Question { questions }) = call.family else {
        return None;
    };
    (!questions.is_empty()).then(|| Box::new(Ask { questions }) as Box<dyn ToolView + 'a>)
}

struct Ask<'a> {
    questions: &'a [AskedQuestion],
}

impl ToolView for Ask<'_> {
    fn header(&self, _call: &Call<'_>, _cwd: &Path) -> Header {
        let questions = self.questions;
        Header::new(IconName::CircleQuestionMark, Verb("ask"))
            .argument(Argument::plain(one_line(&questions[0].question)))
            .chip(
                (questions.len() > 1)
                    .then(|| Chip::Count(tr_s!("tools.questions", count = questions.len()))),
            )
    }

    fn body(&self, call: &Call<'_>, ctx: &mut ToolCtx<'_, '_>) -> Widget {
        let cx = ctx.app();
        let theme = cx.theme();
        let questions = self.questions.iter().enumerate().map(|(index, question)| {
            let chosen = &question.answers;
            let options = question.options.iter().map(|choice| {
                let picked = chosen.contains(&choice.label);
                kids!(hstack()
                    .full_min()
                    .gap(8.0)
                    .items_start(), block().fixed().pad_top(2.0).child(
                            Icon::new(if picked {
                                IconName::CircleCheck
                            } else {
                                IconName::CircleDashed
                            })
                            .ink(if picked {
                                theme.success_foreground
                            } else {
                                theme.muted_foreground
                            }),
                        ), kids!(vstack()
                            .min_width(0.0), block()
                                    .ink(if picked {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .when(picked, |label| label.font_medium())
                                    .child(choice.label.clone()), if !choice.description.is_empty() => block()
                                        .ink(theme.muted_foreground)
                                        .whitespace_normal()
                                        .child(choice.description.clone())))
            });
            let typed = chosen.iter().filter(|answer| {
                !question
                    .options
                    .iter()
                    .any(|choice| &choice.label == *answer)
            });
            let selector = format!("tool-question-{}-{index}", call.id());
            kids!(vstack()
                .full_min()
                .gap(4.0)
                .dbg(selector), block()
                        .font_medium()
                        .ink(theme.foreground)
                        .whitespace_normal()
                        .child(question.question.clone()), ..options, ..typed.map(|answer| {
                    block()
                        .ink(theme.foreground)
                        .child(tr!("tools.answered", answer = answer))
                }))
                .widget()
        });
        let questions = vstack()
            .full_min()
            .gap(12.0)
            .text_secondary(false, cx)
            .children(questions)
            .widget();
        let raw = call
            .output
            .filter(|output| !output.trim().is_empty())
            .map(|output| super::raw_section(call.entry, output, ctx));
        super::body(std::iter::once(questions).chain(raw))
    }

    fn copy_items(&self, call: &Call<'_>) -> Vec<(String, String)> {
        let questions = self
            .questions
            .iter()
            .map(|question| question.question.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        copy_pairs([
            ("chat.copy_text", questions.as_str()),
            ("chat.copy_output", call.output.unwrap_or_default()),
        ])
    }
}

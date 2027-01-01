use super::super::*;
use crate::material::event_card;
use crate::scene::Decorate as _;
use tcode_core::session::PendingUserInput;

crate::tr_scope!("userinput.");

impl Composer {
    pub(in super::super) fn pending_user_input(&self, cx: &ClientUi) -> Option<PendingUserInput> {
        self.composer_state(cx).pending_user_input.clone()
    }

    pub(in super::super) fn sync_user_input_state(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let current = self.composer_state(cx).pending_user_input.clone();
        let current_id = current.as_ref().map(|pending| pending.request_id.clone());
        if current_id != self.ui_request_id {
            self.ui_request_id = current_id;
            self.ui_question_index = 0;
            self.ui_selections.clear();
            self.ui_dismissed_request_id = None;
            self.ui_expanded = current
                .as_ref()
                .is_some_and(|pending| pending.delivery.is_blocking());
            let prefill = question_prefill(
                current
                    .as_ref()
                    .map_or(&[][..], |pending| pending.questions.as_slice()),
                0,
            );
            self.user_input_custom.update(cx, |state, cx| {
                state.set_value(prefill, window, cx);
            });
        }
    }

    pub(in super::super) fn render_user_input_panel(
        &self,
        pending: &PendingUserInput,
        asker: Option<tcode_protocol::SubagentAsking>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let hidden = !pending.delivery.is_blocking()
            && self.ui_dismissed_request_id.as_ref() == Some(&pending.request_id);
        crate::motion::keyed::keyed_owned(
            &self.motion,
            self.motion_key(format_args!("user-input-{}", pending.request_id)),
            crate::motion::keyed::Fold::Down,
            [(
                smol_str::SmolStr::from(if hidden { "pill" } else { "card" }),
                hidden,
            )],
            window,
            cx,
            |_, hidden, window, cx| {
                if *hidden {
                    self.render_user_input_pill(cx)
                } else {
                    self.render_user_input_card(pending, asker.as_ref(), window, cx)
                }
            },
        )
        .render(vstack().fill_width())
    }

    fn render_user_input_pill(&self, cx: &mut ModelCx<Self>) -> Widget {
        hstack()
            .fill_width()
            .child(
                Button::new("ui-reveal")
                    .motion(&self.button_motion())
                    .dbg("ui-reveal")
                    .ghost_xs()
                    .touch(self.compact)
                    .icon(IconName::Info)
                    .label(t!("async_header"))
                    .tooltip(t!("answer"))
                    .on_activate(cx.handler(|this, _, _, cx| {
                        this.ui_dismissed_request_id = None;
                        this.ui_expanded = true;
                        cx.changed();
                    })),
            )
            .widget()
    }

    fn render_user_input_card(
        &self,
        pending: &PendingUserInput,
        asker: Option<&tcode_protocol::SubagentAsking>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let request_id = pending.request_id.clone();
        let blocking = pending.delivery.is_blocking();
        let questions = pending.questions.clone();
        let total = questions.len();
        let index = self.ui_question_index.min(total.saturating_sub(1));
        let Some(question) = questions.get(index).cloned() else {
            return crate::empty();
        };
        let muted = cx.theme().muted_foreground;
        let expanded = self.ui_expanded;
        let multi = question.multi_select;

        let toggle = Button::new("ui-toggle")
            .motion(&self.button_motion())
            .dbg("ui-toggle")
            .ghost_xs()
            .touch(self.compact)
            .icon({
                let turn = self.motion.transition(
                    self.motion_key(format_args!("ui-toggle-{request_id}")),
                    if expanded { 1f32 } else { 0. },
                    window,
                    cx,
                );
                Icon::new(IconName::ChevronUp).rotate(turn * std::f32::consts::PI)
            })
            .tooltip(if expanded {
                t!("collapse")
            } else {
                t!("answer")
            })
            .on_activate(cx.handler(|this, _, _, cx| {
                cx.stop_propagation();
                this.ui_expanded = !this.ui_expanded;
                cx.changed();
            }));
        let title = if !question.header.trim().is_empty() {
            question.header.clone()
        } else {
            ts!("async_header")
        };
        let mut strip = kids!(crate::material::accessible_clickable(
            event_card::header(true, cx),
            "ui-strip",
            Role::Button,
            title.clone(),
            cx,
        )
        .pointer(), event_card::icon_tile(IconName::CircleQuestionMark, cx), block()
                .text_token(&cx.theme().tokens.typography.sm)
                .font_medium()
                .map_view(|text| {
                    if expanded {
                        text.min_width(0.0).flex_shrink(1.).child(title)
                    } else {
                        text.fixed()
                            .max_width(crate::scene::fraction(0.5))
                            .clip()
                            .child(fade_text(title))
                    }
                }), if question.optional => block()
                    .fixed()
                    .text_secondary(self.compact, cx)
                    .child(t!("optional")), {
            let preview = self.motion.transition(
                self.motion_key(format_args!("ui-preview-{request_id}")),
                if expanded { 0f32 } else { 1. },
                window,
                cx,
            );
            block()
                .grow_clip()
                .opacity(preview)
                .text_body(self.compact, cx)
                .ink(muted)
                .when(preview > 0., |text| {
                    text.child(fade_text(question.question.clone()))
                })
        })
        .when(total > 1, |strip| {
            let questions_previous = questions.clone();
            let questions_next = questions.clone();
            kids!(
                strip,
                Button::new("ui-prev")
                    .motion(&self.button_motion())
                    .dbg("ui-prev")
                    .ghost_xs()
                    .touch(self.compact)
                    .icon(IconName::ChevronLeft)
                    .disabled(index == 0)
                    .tooltip(t!("previous"))
                    .on_activate(cx.handler(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.ui_expanded = true;
                        this.ui_go(-1, &questions_previous, window, cx);
                    })),
                block()
                    .fixed()
                    .text_secondary(self.compact, cx)
                    .child(fade_text(t!(
                        "question_count",
                        index = index + 1,
                        total = total
                    ))),
                Button::new("ui-next")
                    .motion(&self.button_motion())
                    .dbg("ui-next")
                    .ghost_xs()
                    .touch(self.compact)
                    .icon(IconName::ChevronRight)
                    .disabled(index + 1 >= total)
                    .tooltip(t!("next_question"))
                    .on_activate(cx.handler(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.ui_expanded = true;
                        this.ui_go(1, &questions_next, window, cx);
                    }))
            )
        })
        .child(toggle);
        if !blocking {
            let request_dismiss = request_id.clone();
            strip = strip.child(
                Button::new("ui-dismiss")
                    .motion(&self.button_motion())
                    .dbg("ui-dismiss")
                    .ghost_xs()
                    .touch(self.compact)
                    .icon(IconName::Close)
                    .tooltip(t!("dismiss"))
                    .on_activate(cx.handler(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.ui_dismissed_request_id = Some(request_dismiss.clone());
                        cx.changed();
                    })),
            );
        }
        let strip = strip.on_activate(cx.handler(|this, _, _, cx| {
            this.ui_expanded = !this.ui_expanded;
            cx.changed();
        }));

        let card = event_card::raised_event_card(cx)
            .dbg("ui-card")
            .child(strip)
            .when_some(asker, |card, asker| {
                card.child(self.render_asker(asker, cx))
            });
        let body = self.motion.cross_fade(
            self.motion_key(format_args!("ui-question-{request_id}")),
            index,
            window,
            cx,
            |index, window, cx| {
                let question = questions[*index].clone();
                self.render_user_input_question(&questions, &question, &request_id, window, cx)
            },
        );
        let confirm = (multi && user_input_answered(&question, &self.ui_selections))
            .then(|| user_input_all_answered(&questions, &self.ui_selections));
        let confirm = self
            .motion
            .shown(
                self.motion_key(format_args!("ui-confirm-{request_id}")),
                confirm,
                window,
                cx,
            )
            .map(|shown| {
                let questions_confirm = questions.clone();
                let request_id = request_id.clone();
                shown.fold_across(
                    block().pad_left(8.0).child(
                        Button::new("ui-confirm")
                            .motion(&self.button_motion())
                            .dbg("ui-confirm")
                            .primary()
                            .chip()
                            .touch(self.compact)
                            .label(if shown.value {
                                t!("done")
                            } else {
                                t!("next_question")
                            })
                            .on_activate(cx.handler(move |this, _, window, cx| {
                                let text =
                                    this.user_input_custom.read(cx).value().trim().to_string();
                                if !text.is_empty() {
                                    this.record_custom_answer(&questions_confirm, text);
                                }
                                this.ui_move_on(&questions_confirm, request_id.clone(), window, cx);
                            })),
                    ),
                )
            });
        let custom_input = self.user_input_custom.clone();
        let custom_has_text = !custom_input.read(cx).value().trim().is_empty();
        let skips = question.optional && !custom_has_text;
        let answer_key = crate::hash_key(&custom_input.read(cx).value());
        let answer_focus = custom_input.read(cx).focus_handle(cx);
        let answer_height = self.user_input_custom_height.clone();
        let send = Button::new("ui-custom-submit")
            .motion(&self.button_motion())
            .icon(IconName::ArrowUp)
            .ghost_xs()
            .touch(self.compact)
            .disabled(!custom_has_text && !skips)
            .tooltip(question_send_tooltip(skips))
            .on_activate(cx.handler(move |this, _, window, cx| {
                this.submit_custom_user_input(&custom_input, window, cx);
            }));
        let custom_answer = question_custom_box(
            crate::motion::SizeGlide::new(
                &self.user_input_custom_glide,
                Textarea::new(&self.user_input_custom)
                    .placeholder(t!("custom_placeholder"))
                    .appearance(false),
            )
            .on_change(answer_key),
            send,
            cx,
        )
        .dbg("ui-custom-answer")
        .on_layout(move |bounds, window, cx| {
            if answer_height.replace(bounds.height) != bounds.height
                && answer_focus.is_focused(window)
                && let Some(target) = answer_focus.target()
            {
                cx.request(move |_, cx| target.reveal(cx));
            }
        });

        let hint = if multi {
            Some(t!("multi_hint"))
        } else if !blocking {
            Some(t!("async_hint"))
        } else {
            None
        };
        let footer = (hint.is_some() || confirm.is_some()).then(|| {
            kids!(
                event_card::footer(cx),
                block()
                    .grow_min()
                    .text_secondary(self.compact, cx)
                    .children(hint),
                ..confirm
            )
        });

        card.child(
            crate::widgets::Collapsible::new(
                self.motion_id(format_args!("ui-answer-{request_id}")),
                expanded,
            )
            .motion(&self.motion)
            .fill_width()
            .content(vstack().fill_width().map_view(|content| {
                if self.view_only(cx) {
                    kids!(
                        content,
                        event_card::section(cx).child(body),
                        event_card::section(cx)
                            .text_secondary(self.compact, cx)
                            .child(crate::composer::not_answerable(&self.workspace_store, cx))
                    )
                } else {
                    kids!(
                        content,
                        kids!(event_card::section(cx), body, custom_answer),
                        ..footer
                    )
                }
            })),
        )
        .widget()
    }

    fn render_user_input_question(
        &self,
        questions: &[UserInputQuestion],
        question: &UserInputQuestion,
        request_id: &str,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let request_id = request_id.to_owned();
        let muted = cx.theme().muted_foreground;
        let primary = cx.theme().primary;
        let multi = question.multi_select;
        let view_only = self.view_only(cx);
        let blocking = self
            .pending_user_input(cx)
            .is_none_or(|pending| pending.delivery.is_blocking());
        let selected = self
            .ui_selections
            .get(&question.id)
            .cloned()
            .unwrap_or_default();
        let mut options = vstack()
            .id("ui-options")
            .role(Role::ListBox)
            .aria_label(question.question.clone())
            .fill_width()
            .gap(4.0);
        for (opt_index, option) in question.options.iter().enumerate() {
            let is_selected = selected.iter().any(|l| l == &option.label);
            let label = option.label.clone();
            let question_for_click = question.clone();
            let questions_for_click = questions.to_vec();
            let request_for_click = request_id.clone();
            let chosen = self.motion.transition(
                self.motion_key(format_args!(
                    "ui-opt-{request_id}-{}-{opt_index}",
                    question.id
                )),
                if is_selected { 1f32 } else { 0. },
                window,
                cx,
            );
            let border = self.motion.transition(
                self.motion_key(format_args!(
                    "ui-opt-border-{request_id}-{}-{opt_index}",
                    question.id
                )),
                if is_selected { primary } else { muted },
                window,
                cx,
            );
            options = options.child(
                question_option_row(
                    ("ui-opt", opt_index),
                    self.compact,
                    is_selected,
                    multi,
                    border,
                    chosen,
                    blocking.then_some(opt_index + 1),
                    option,
                    cx,
                )
                .dbg(format!("ui-opt-{opt_index}"))
                .when(!view_only, |row| row.pointer())
                .background(cx.theme().list_active.opacity(chosen))
                .on_activate(cx.handler(move |this, _, window, cx| {
                    if this.view_only(cx) {
                        return;
                    }
                    this.ui_toggle_option(&question_for_click, label.clone(), cx);
                    if !multi {
                        this.ui_advance_or_submit(
                            &questions_for_click,
                            request_for_click.clone(),
                            window,
                            cx,
                        );
                    }
                })),
            );
        }
        let body_cap = (window.viewport_size().height * 0.4).clamp(120., 360.);
        block()
            .id("user-input-body-scroll")
            .fill_width()
            .max_height(body_cap)
            .overflow_y_scroll_area()
            .child(kids!(vstack()
                    .fill_width()
                    .gap(8.0), crate::typography::body(
                        question.question.clone(),
                        self.compact,
                        cx,
                    ), if !question.options.is_empty() => options))
            .widget()
    }

    pub(in super::super) fn handle_user_input_digit(
        &mut self,
        ev: &fuju::KeyInput,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> bool {
        if ev.modifiers != Default::default() || !self.input.read(cx).value().is_empty() {
            return false;
        }
        let Some(PendingUserInput {
            request_id,
            questions,
            delivery,
            ..
        }) = self.pending_user_input(cx)
        else {
            return false;
        };
        if !delivery.is_blocking() || self.view_only(cx) {
            return false;
        }
        let index = self
            .ui_question_index
            .min(questions.len().saturating_sub(1));
        let Some(question) = questions.get(index).cloned() else {
            return false;
        };
        let Ok(n) = ev.key.parse::<usize>() else {
            return false;
        };
        if n < 1 || n > question.options.len() {
            return false;
        }
        let label = question.options[n - 1].label.clone();
        self.ui_toggle_option(&question, label, cx);
        if !question.multi_select {
            self.ui_advance_or_submit(&questions, request_id, window, cx);
        }
        true
    }

    pub(in super::super) fn ui_toggle_option(
        &mut self,
        question: &UserInputQuestion,
        label: String,
        cx: &mut ModelCx<Self>,
    ) {
        toggle_user_input_option(&mut self.ui_selections, question, label);
        cx.changed();
    }

    pub(in super::super) fn submit_custom_user_input(
        &mut self,
        input: &Model<TextareaState>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let Some(PendingUserInput {
            request_id,
            questions,
            ..
        }) = self.pending_user_input(cx)
        else {
            return;
        };
        let index = self
            .ui_question_index
            .min(questions.len().saturating_sub(1));
        let text = input.read(cx).value().to_string();
        if !questions.get(index).is_some_and(|question| {
            submit_typed_user_input(&mut self.ui_selections, question, &text)
        }) {
            return;
        }
        input.update(cx, |state, cx| state.set_value("", window, cx));
        self.ui_advance_or_submit(&questions, request_id, window, cx);
        cx.changed();
    }

    fn record_custom_answer(&mut self, questions: &[UserInputQuestion], text: String) {
        let index = self
            .ui_question_index
            .min(questions.len().saturating_sub(1));
        if let Some(question) = questions.get(index) {
            record_typed_user_input(&mut self.ui_selections, question, text);
        }
    }

    pub(in super::super) fn ui_go(
        &mut self,
        delta: i32,
        questions: &[UserInputQuestion],
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let next = self.ui_question_index as i32 + delta;
        if next >= 0 {
            self.ui_question_index = next as usize;
            self.seed_user_input_prefill(questions, window, cx);
            cx.changed();
        }
    }

    pub(in super::super) fn seed_user_input_prefill(
        &mut self,
        questions: &[UserInputQuestion],
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let prefill = question_prefill(questions, self.ui_question_index);
        self.user_input_custom
            .update(cx, |state, cx| state.set_value(prefill, window, cx));
    }

    pub(in super::super) fn ui_advance_or_submit(
        &mut self,
        questions: &[UserInputQuestion],
        request_id: String,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let questions = questions.to_vec();
        let at = self.ui_question_index;
        cx.spawn_in(window, async move |this, cx| {
            cx.clock()
                .sleep(std::time::Duration::from_millis(200))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.ui_question_index != at
                    || this.ui_request_id.as_deref() != Some(&request_id)
                {
                    return;
                }
                this.ui_move_on(&questions, request_id, window, cx);
            });
        })
        .detach();
    }

    fn ui_move_on(
        &mut self,
        questions: &[UserInputQuestion],
        request_id: String,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        match user_input_step(questions, &self.ui_selections, self.ui_question_index) {
            Some(UserInputStep::Send(answers)) => self.ui_submit(answers, request_id, window, cx),
            Some(UserInputStep::Question(next)) => {
                self.ui_question_index = next;
                self.seed_user_input_prefill(questions, window, cx);
                cx.changed();
            }
            None => {}
        }
    }

    fn ui_submit(
        &mut self,
        answers: serde_json::Map<String, serde_json::Value>,
        request_id: String,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.user_input_custom
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.ui_selections.clear();
        self.ui_question_index = 0;
        self.workspace_store.update(cx, |store, _cx| {
            store.respond_user_input_for(
                self.session_id.clone().unwrap_or_default(),
                request_id,
                answers,
            )
        });
        cx.changed();
    }
}

pub(crate) fn question_send_tooltip(skips: bool) -> Cow<'static, str> {
    if skips {
        t!("skip")
    } else {
        t!("submit_custom")
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn question_option_row(
    id: impl Into<crate::scene::ViewKey>,
    compact: bool,
    selected: bool,
    multi: bool,
    border: fuju::Color,
    chosen: f32,
    number: Option<usize>,
    option: &agent::UserInputOption,
    cx: &ClientUi,
) -> crate::scene::Block {
    let theme = cx.theme();
    let mark = block()
        .size(16.)
        .fixed()
        .center()
        .round(if multi {
            5.
        } else {
            crate::material::radius_input(cx)
        })
        .border(1.)
        .border_color(border)
        .background(theme.primary.opacity(chosen))
        .child(
            block()
                .size(6. * chosen)
                .pill()
                .background(fuju::Color::WHITE.opacity(chosen)),
        );
    kids!(
        crate::material::menu_item_frame(compact, crate::material::ItemFill::Hover, cx)
            .id(id)
            .role(fuju::Role::Option)
            .aria_label(option.label.clone())
            .aria_selected(selected)
            .fixed()
            .fill_width()
            .items_start()
            .text_body(compact, cx),
        block()
            .fixed()
            .pad_top(theme.tokens.spacing.xxs)
            .child(mark),
        kids!(vstack()
        .grow_min()
        .gap(2.0), hstack()
                .gap(6.0)
                .items_start()
                .when_some(number, |row, n| {
                    row.child(
                        block()
                            .fixed()
                            .ink(theme.muted_foreground)
                            .child(n.to_string()),
                    )
                })
                .child(block().grow_min().child(option.label.clone())), if !option.description.is_empty() => crate::typography::secondary(
                option.description.clone(),
                compact,
                cx,
            ))
    )
}

pub(crate) fn question_custom_box(
    input: impl crate::scene::IntoWidget,
    send: impl crate::scene::IntoWidget,
    cx: &ClientUi,
) -> crate::scene::Block {
    let theme = cx.theme();
    kids!(
        hstack()
            .fill_width()
            .items_center()
            .gap(8.0)
            .pad_left(8.0)
            .round(crate::material::radius_input(cx))
            .border(1.)
            .border_color(theme.input)
            .background(theme.background),
        block().grow_min().child(input),
        block().fixed().self_end().child(send)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_frames::TestPage;

    fn question(id: &str) -> UserInputQuestion {
        UserInputQuestion {
            id: id.into(),
            header: id.into(),
            question: format!("{id}?"),
            options: vec![agent::UserInputOption {
                label: "Yes".into(),
                description: String::new(),
            }],
            multi_select: false,
            prefill: None,
            optional: false,
        }
    }

    fn question_card(
        cx: &mut TestPage,
        questions: Vec<UserInputQuestion>,
        delivery: agent::UserInputDelivery,
    ) -> impl FnMut(&'static str) -> ((bool, usize), bool, bool) {
        let crate::chat::tests::RunningThread {
            store,
            session_id,
            provider,
            ..
        } = crate::chat::tests::running_thread(
            cx,
            vec![
                agent::AgentEvent::TurnStarted {
                    turn_id: "turn".into(),
                },
                agent::AgentEvent::UserInputRequested {
                    request_id: "ask".into(),
                    parent_item_id: None,
                    questions,
                    delivery,
                },
            ],
            |store, cx| {
                store
                    .sole_status(cx)
                    .is_some_and(|status| status.pending_user_input.is_some())
            },
        );
        cx.on_quit(move || drop(provider));
        let (composer, cx) =
            cx.mount(|window, cx| Composer::new(store.clone(), Some(session_id), window, cx));
        cx.resize(fuju::Size::new(800., 600.));
        cx.update(|_, cx| cx.set_reduce_motion(true));
        move |selector: &'static str| {
            cx.update(|window, cx| window.draw(cx).clear(cx));
            if !selector.is_empty() {
                let bounds = cx.bounds(selector).expect(selector);
                cx.click_at(bounds.center(), Default::default());
                cx.update(|window, cx| window.draw(cx).clear(cx));
            }
            (
                composer.read_with(cx, |composer, _| {
                    (composer.ui_expanded, composer.ui_question_index)
                }),
                cx.bounds("ui-toggle").is_some(),
                cx.bounds("ui-dismiss").is_some(),
            )
        }
    }

    #[test]
    fn async_question_strip_controls() {
        let cx = &mut crate::test_frames::TestPage::new();
        let mut click = question_card(
            cx,
            vec![question("first"), question("second")],
            agent::UserInputDelivery::Async,
        );
        assert_eq!(click(""), ((false, 0), true, true));
        assert_eq!(click("ui-toggle"), ((true, 0), true, true));
        assert_eq!(click("ui-next"), ((true, 1), true, true));
        assert_eq!(click("ui-prev"), ((true, 0), true, true));
        assert_eq!(click("ui-toggle"), ((false, 0), true, true));
        assert_eq!(click("ui-dismiss"), ((false, 0), false, false));
        assert_eq!(click("ui-reveal"), ((true, 0), true, true));
    }

    #[test]
    fn blocking_question_collapses_but_stays() {
        let cx = &mut crate::test_frames::TestPage::new();
        let mut click = question_card(
            cx,
            vec![question("first"), question("second")],
            agent::UserInputDelivery::Blocking,
        );
        assert_eq!(click(""), ((true, 0), true, false));
        assert_eq!(click("ui-toggle"), ((false, 0), true, false));
        assert_eq!(click("ui-next"), ((true, 1), true, false));
    }

    #[test]
    fn multi_select_question_is_confirmed_onward() {
        let cx = &mut crate::test_frames::TestPage::new();
        let mut click = question_card(
            cx,
            vec![
                UserInputQuestion {
                    multi_select: true,
                    ..question("first")
                },
                question("second"),
            ],
            agent::UserInputDelivery::Blocking,
        );
        assert_eq!(click("ui-opt-0"), ((true, 0), true, false));
        assert_eq!(click("ui-confirm"), ((true, 1), true, false));
    }
}

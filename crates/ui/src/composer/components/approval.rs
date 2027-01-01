use super::super::*;
use crate::material::event_card;
use crate::scene::Decorate as _;

crate::tr_scope!("approval.");

const DETAIL_MAX_HEIGHT: f32 = 240.;

impl Composer {
    pub(in super::super) fn render_approval_panel(
        &self,
        request: &ApprovalRequest,
        count: usize,
        asker: Option<tcode_protocol::SubagentAsking>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        self.motion.cross_fade(
            self.motion_key("approval-request"),
            (request.clone(), asker),
            window,
            cx,
            |(request, asker), window, cx| {
                self.render_approval(request, count, asker.as_ref(), window, cx)
            },
        )
    }

    fn render_approval(
        &self,
        request: &ApprovalRequest,
        count: usize,
        asker: Option<&tcode_protocol::SubagentAsking>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let answerable = approval_answerable(request, self.workspace_store.read(cx));
        let summary = match &request.kind {
            ApprovalKind::ExecCommand { .. } => {
                if self.compact {
                    tr!("mobile.command_requested")
                } else {
                    t!("command_requested")
                }
            }
            ApprovalKind::FileRead { .. } => {
                if self.compact {
                    tr!("mobile.read_requested")
                } else {
                    t!("file_read_requested")
                }
            }
            ApprovalKind::FileChange { .. } => {
                if self.compact {
                    tr!("mobile.files_requested")
                } else {
                    t!("file_requested")
                }
            }
            ApprovalKind::ToolUse { .. } => {
                if self.compact {
                    tr!("mobile.tool_requested")
                } else {
                    t!("tool_requested")
                }
            }
            ApprovalKind::Plan { .. } => t!("plan_requested"),
        };
        let icon = match &request.kind {
            ApprovalKind::ExecCommand { .. } => IconName::SquareTerminal,
            ApprovalKind::FileRead { .. } => IconName::FileText,
            ApprovalKind::FileChange { .. } => IconName::Pencil,
            ApprovalKind::ToolUse { .. } => IconName::Puzzle,
            ApprovalKind::Plan { .. } => IconName::Map,
        };
        let muted = cx.theme().muted_foreground;

        let detail_area = |content: Widget| {
            block()
                .id("approval-detail-scroll")
                .fill_width()
                .max_height(DETAIL_MAX_HEIGHT)
                .overflow_y_scroll_area()
                .child(content)
                .widget()
        };
        let detail: Widget = match &request.kind {
            ApprovalKind::ExecCommand {
                command,
                cwd,
                description,
            } => detail_area(
                vstack()
                    .gap(4.0)
                    .child(crate::typography::code(command.clone(), cx))
                    .when_some(description.clone(), |this, description| {
                        this.child(crate::typography::secondary(description, self.compact, cx))
                    })
                    .when_some(cwd.clone(), |this, cwd| {
                        this.child(crate::typography::secondary(
                            t!("in_directory", cwd = cwd),
                            self.compact,
                            cx,
                        ))
                    })
                    .widget(),
            ),
            ApprovalKind::FileChange { changes, .. } => {
                let changes = Rc::new(changes.clone());
                let last = changes.len().saturating_sub(1);
                block()
                    .dbg("approval-detail")
                    .fill_width()
                    .child(
                        crate::scroll::VirtualList::measured(
                            "approval-detail-scroll",
                            changes.len(),
                            move |index, _, cx| {
                                let change = &changes[index];
                                block()
                                    .dbg(format!("approval-change-{index}"))
                                    .when(index < last, |row| row.pad_bottom(2.0))
                                    .text_code(cx)
                                    .child(format!(
                                        "{} {}",
                                        file_change_kind_label(change.kind),
                                        change.path
                                    ))
                            },
                        )
                        .fill_width()
                        .max_height(DETAIL_MAX_HEIGHT),
                    )
                    .widget()
            }
            ApprovalKind::FileRead { detail } => {
                detail_area(crate::typography::code(detail.clone(), cx).widget())
            }
            ApprovalKind::Plan { markdown, .. } => {
                detail_area(crate::typography::body(markdown.clone(), self.compact, cx).widget())
            }
            ApprovalKind::ToolUse {
                name,
                input,
                detail,
            } => {
                let input = input.to_string();
                detail_area(
                    kids!(vstack()
                        .gap(4.0), if !detail.is_empty() && *detail != *name && *detail != input => crate::typography::body(
                                    detail.clone(),
                                    self.compact,
                                    cx,
                                ), crate::typography::code(format!("{name} {input}"), cx))
                        .widget(),
                )
            }
        };

        let pending = self
            .workspace_store
            .read(cx)
            .approval_delivery_pending_for(self.session_id.as_deref(), &request.id);
        let expanded = self.approval_expanded;

        let gap = cx.theme().tokens.spacing.sm;
        let connected = self
            .workspace_store
            .read(cx)
            .connection_state()
            .is_connected();
        let delivery = self
            .motion
            .shown(
                self.motion_key(format_args!("approval-delivery-{}", request.id)),
                pending.then_some(connected),
                window,
                cx,
            )
            .map(|shown| {
                let line = self.motion.cross_fade_part(
                    self.motion_key(format_args!("approval-delivery-text-{}", request.id)),
                    shown.value,
                    window,
                    cx,
                    |connected, _, _| {
                        block()
                            .child(tr!(if *connected {
                                "chat.sending"
                            } else {
                                "chat.waiting_connection"
                            }))
                            .widget()
                    },
                );
                shown.fold(
                    block()
                        .pad_x(crate::material::CARD_INSET)
                        .pad_bottom(gap)
                        .text_secondary(self.compact, cx)
                        .child(line),
                )
            });
        let offline = self
            .motion
            .shown(
                self.motion_key(format_args!("approval-offline-{}", request.id)),
                (!self.interactive(cx)).then_some(()),
                window,
                cx,
            )
            .map(|shown| {
                shown.fold(
                    block()
                        .pad_x(crate::material::CARD_INSET)
                        .pad_bottom(gap)
                        .text_body(self.compact, cx)
                        .ink(muted)
                        .child(tr!("mobile.offline_action")),
                )
            });
        let detail = crate::widgets::Collapsible::new(
            self.motion_id(format_args!("approval-detail-{}", request.id)),
            expanded,
        )
        .motion(&self.motion)
        .fill_width()
        .content(
            event_card::section(cx)
                .gap(4.0)
                .child(detail)
                .when_some(request.reason.clone(), |this, reason| {
                    this.child(
                        block()
                            .dbg("approval-reason")
                            .text_body(self.compact, cx)
                            .child(reason),
                    )
                })
                .when_some(request.blocked_path.clone(), |this, path| {
                    this.child(crate::typography::secondary(
                        t!("blocked_path", path = path),
                        self.compact,
                        cx,
                    ))
                }),
        );

        kids!(event_card::raised_event_card(cx)
            .dbg("approval-card")
            .child(
                kids!(crate::material::accessible_clickable(
                    event_card::header(true, cx),
                    "approval-header",
                    Role::Button,
                    summary.clone(),
                    cx,
                )
                .when(self.compact, |header| {
                    header.min_height(crate::material::TOUCH_TARGET)
                })
                .pointer()
                .on_activate(cx.handler(|this, _, _, cx| {
                    this.approval_expanded = !this.approval_expanded;
                    cx.changed();
                })), event_card::icon_tile(icon, cx), event_card::header_text(summary, None, cx), event_card::status(
                    None,
                    if self.compact {
                        tr!("mobile.approval")
                    } else {
                        t!("pending")
                    }
                    .into_owned(),
                    cx.theme().primary,
                    cx,
                ), if count > 1 => block()
                            .fixed()
                            .text_secondary(self.compact, cx)
                            .child(format!("1/{count}")), crate::widgets::Chevron::new(
                        self.motion_id(format_args!("approval-chevron-{}", request.id)),
                        expanded,
                    )
                    .owned(&self.motion)
                    .ink(muted)),
            )
            .when_some(asker, |card, asker| {
                card.child(self.render_asker(asker, cx))
            }), ..delivery, ..offline, detail, if !answerable => event_card::section(cx)
                        .text_secondary(self.compact, cx)
                        .child(not_answerable(&self.workspace_store, cx)))
            .when(answerable, |card| {
                let respond = cx.owner().downgrade();
                card.child(
                    event_card::footer(cx)
                        .items_start()
                        .child(approval_decisions(
                            "approval",
                            request,
                            self.interactive(cx) && !pending,
                            self.compact,
                            &self.button_motion(),
                            Rc::new(move |request_id, decision, _, cx| {
                                respond
                                    .update(cx, |this, cx| this.respond(request_id, decision, cx))
                                    .ok();
                            }),
                        )),
                )
            })
            .widget()
    }

    pub(in super::super) fn render_asker(
        &self,
        asker: &tcode_protocol::SubagentAsking,
        cx: &ClientUi,
    ) -> impl crate::scene::IntoWidget {
        let (name, description) = crate::workflow_run::asker_named(asker);
        let description = description.split_whitespace().collect::<Vec<_>>().join(" ");
        kids!(hstack()
            .dbg("request-asker")
            .fill_width()
            .pad_x(crate::material::CARD_INSET)
            .pad_bottom(cx.theme().tokens.spacing.sm)
            .min_width(0.0)
            .gap(6.0)
            .flex_wrap()
            .items_center()
            .text_secondary(self.compact, cx), kids!(hstack()
                    .fixed()
                    .gap(4.0)
                    .pad_x(6.0)
                    .items_center()
                    .round(crate::material::radius_chip(cx))
                    .background(cx.theme().muted)
                    .text_caption(cx), Icon::new(IconName::Bot).xsmall(), tr!("composer.subagent")), block()
                    .min_width(0.0)
                    .flex_shrink(1.)
                    .font_medium()
                    .fg(cx)
                    .child(name.to_owned()), if !description.is_empty() => block().min_width(0.0).child(format!("· {description}")))
    }

    pub(in super::super) fn respond(
        &mut self,
        request_id: String,
        decision: ApprovalDecision,
        cx: &mut ModelCx<Self>,
    ) {
        self.workspace_store.update(cx, |store, _cx| {
            store.respond_approval_for(
                self.session_id.clone().unwrap_or_default(),
                request_id,
                decision,
            )
        });
    }
}

pub(crate) fn approval_answerable(request: &ApprovalRequest, store: &WorkspaceStore) -> bool {
    !store.view_only()
        && (matches!(request.kind, ApprovalKind::Plan { .. })
            || store.space_allows(|policy| {
                policy.approval != tcode_protocol::SpaceApproval::ReviewedOnly
            }))
}

pub(crate) fn not_answerable(store: &Model<WorkspaceStore>, cx: &ClientUi) -> smol_str::SmolStr {
    let store = store.read(cx);
    if store.view_only() {
        tr!("machines.access.composer", machine = store.host_title())
    } else {
        t!("space_reviewed_only")
    }
    .into_owned()
    .into()
}

pub(crate) type Decide = Rc<dyn Fn(String, ApprovalDecision, &mut Surface, &mut ClientUi)>;

pub(crate) fn approval_decisions(
    id: &str,
    request: &ApprovalRequest,
    enabled: bool,
    compact: bool,
    motion: &crate::motion::owned::Owned,
    decide: Decide,
) -> crate::scene::Block {
    let mut options = hstack().grow_min().gap(8.0).items_center().flex_wrap();
    for option in &request.options {
        let request_id = request.id.clone();
        let option_id = option.id.clone();
        let rejects = matches!(
            option.kind,
            ApprovalOptionKind::RejectOnce | ApprovalOptionKind::RejectAlways
        );
        let id = ss!("{id}-option-{}", option.id);
        let decide = decide.clone();
        let button = Button::new(id.clone())
            .motion(motion)
            .chip()
            .touch(compact)
            .disabled(!enabled)
            .label(option.label.clone())
            .when(rejects, |button| button.danger().outline())
            .dbg(id)
            .on_activate(move |_, window, cx| {
                decide(
                    request_id.clone(),
                    ApprovalDecision::Option(option_id.clone()),
                    window,
                    cx,
                );
            });
        options = options.child(button);
    }
    let request_id = request.id.clone();
    let cancel = ss!("{id}-cancel");
    kids!(
        hstack().fill_width().gap(8.0).items_start(),
        options,
        Button::new(cancel.clone())
            .motion(motion)
            .ghost()
            .chip()
            .touch(compact)
            .disabled(!enabled)
            .label(t!("cancel_turn"))
            .dbg(cancel)
            .on_activate(move |_, window, cx| {
                decide(request_id.clone(), ApprovalDecision::Cancel, window, cx);
            })
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_frames::{Driver, TestPage};

    fn composer_with_patch(
        cx: &mut TestPage,
        compact: bool,
        paths: impl Iterator<Item = String>,
    ) -> &mut Driver {
        let changes = paths
            .map(|path| agent::FileChange {
                path,
                kind: agent::FileChangeKind::Modify,
                diff: None,
            })
            .collect();
        composer_with_request(
            cx,
            compact,
            ApprovalKind::FileChange { changes },
            None,
            Vec::new(),
        )
    }

    fn composer_with_request(
        cx: &mut TestPage,
        compact: bool,
        kind: ApprovalKind,
        reason: Option<String>,
        options: Vec<agent::ApprovalOption>,
    ) -> &mut Driver {
        let request = ApprovalRequest {
            id: "patch".into(),
            parent_item_id: None,
            turn_id: None,
            kind,
            reason,
            blocked_path: None,
            options,
        };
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
                agent::AgentEvent::ApprovalRequested(request),
            ],
            |store, cx| {
                store
                    .sole_status(cx)
                    .is_some_and(|status| !status.pending_approvals.is_empty())
            },
        );
        cx.on_quit(move || drop(provider));
        let (_composer, cx) = cx.mount(|window, cx| {
            Composer::new_with_layout(store.clone(), Some(session_id), compact, window, cx)
        });
        cx.resize(if compact {
            fuju::Size::new(393., 852.)
        } else {
            fuju::Size::new(1280., 800.)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
        cx
    }

    #[test]
    fn a_desktop_request_opens_with_what_it_asks_to_do() {
        let cx = &mut crate::test_frames::TestPage::new();
        let cx = composer_with_patch(cx, false, std::iter::once("src/main.rs".to_owned()));
        assert!(
            cx.bounds("approval-change-0").is_some(),
            "the request's detail is shown before anyone clicks its header"
        );
    }

    #[test]
    fn a_request_says_why_the_harness_asks() {
        let cx = &mut crate::test_frames::TestPage::new();
        let cx = composer_with_request(
            cx,
            false,
            ApprovalKind::ExecCommand {
                command: "rm -rf $F/*".into(),
                cwd: None,
                description: Some("Clear the scratch directory".into()),
            },
            Some("Dangerous rm operation detected.".into()),
            Vec::new(),
        );
        assert!(cx.bounds("approval-reason").is_some());
    }
}

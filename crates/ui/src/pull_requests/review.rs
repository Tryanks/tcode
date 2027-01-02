use crate::session::{Subscription, Task};
use tcode_core::{
    pull_request::{
        PullRequestReviewDraft, PullRequestReviewDraftComment, PullRequestReviewDraftEdit,
        PullRequestState,
    },
    session::ReviewSide,
};
use tcode_protocol::{
    PullRequestAction, PullRequestActionResult, PullRequestRejection, PullRequestReviewVerdict,
};

use super::compose::{EditorSpec, LineAnchor, Sheet, Slot, Write};
use super::detail::PullRequestView;
use crate::ui_prelude::*;
use crate::{
    markdown::MarkdownView, material, overlay::Notification, widgets::Popover,
    widgets::choice::Choice, widgets::choice::ChoiceGroup, widgets::input::InputEvent,
    widgets::input::Textarea, widgets::input::TextareaState,
};
crate::tr_scope!("pull_requests.");

#[derive(Default)]
pub(super) struct ReviewSheet {
    verdict: Option<PullRequestReviewVerdict>,
    summary: Option<(Model<TextareaState>, Subscription)>,
    save: Option<Task<()>>,
    stale: Option<String>,
}

pub(super) fn lines_label(start: u32, end: u32, side: ReviewSide) -> String {
    let lines = if start == end {
        t!("conversation.line", line = end)
    } else {
        t!("conversation.lines", start = start, end = end)
    }
    .into_owned();
    match side {
        ReviewSide::Old => format!("{lines} {}", t!("conversation.base_side")),
        ReviewSide::New => lines,
    }
}

impl PullRequestView {
    fn files_head(&self) -> Option<String> {
        self.page()
            .and_then(|page| page.files.data.as_ref())
            .map(|files| files.head.clone())
    }

    fn verdicts(&self) -> Vec<PullRequestReviewVerdict> {
        self.page()
            .and_then(|page| page.conversation.data.as_ref())
            .map(|conversation| conversation.permissions.verdicts.clone())
            .unwrap_or_default()
    }

    fn merged(&self, cx: &ClientUi) -> bool {
        self.link(cx)
            .and_then(|link| link.snapshot)
            .is_some_and(|snapshot| snapshot.state == PullRequestState::Merged)
    }

    pub(super) fn can_review(&self, cx: &ClientUi) -> bool {
        !self.verdicts().is_empty() && !self.read_only(cx) && !self.merged(cx)
    }

    fn stale_head(&self, draft: &PullRequestReviewDraft) -> Option<String> {
        if draft.comments.is_empty() || draft.head.is_empty() {
            return None;
        }
        let current = self
            .writes()
            .and_then(|writes| writes.review.stale.clone())
            .or_else(|| self.files_head())?;
        (current != draft.head).then_some(current)
    }

    fn line_comment_blocked(&self, cx: &ClientUi) -> Option<SmolStr> {
        self.draft(cx)
            .and_then(|draft| self.stale_head(&draft))
            .map(|_| t!("review.move_first").into())
    }

    pub(super) fn line_comment_menu(&self, cx: &ClientUi) -> Option<(bool, SmolStr)> {
        self.can_review(cx).then(|| {
            let open = self
                .writes()
                .is_some_and(|writes| writes.editors.contains_key(&Slot::Line));
            (
                !open && self.line_comment_blocked(cx).is_none(),
                t!("review.add_review_comment").into(),
            )
        })
    }

    pub(super) fn start_line_comment(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(files) = self.page().and_then(|page| page.files.data.clone()) else {
            return;
        };
        let Some(selection) = self
            .page()
            .and_then(|page| page.files_view.list.as_ref())
            .and_then(|list| list.selection.clone())
        else {
            return;
        };
        let anchor = LineAnchor {
            head: files.head.clone(),
            revision: match selection.side {
                ReviewSide::Old => files.base.clone(),
                ReviewSide::New => files.head.clone(),
            },
            path: selection.file.clone(),
            side: selection.side,
            start_line: selection.line_start.min(selection.line_end),
            end_line: selection.line_start.max(selection.line_end),
        };
        self.close_editor(&Slot::Line, cx);
        self.open_editor(
            Slot::Line,
            t!("review.line_placeholder").into(),
            String::new(),
            None,
            window,
            cx,
        );
        if let Some(editor) = self
            .writes_mut()
            .and_then(|writes| writes.editors.get_mut(&Slot::Line))
        {
            editor.anchor = Some(anchor);
        }
        if self.compact(cx) {
            self.open_sheet(Some(Sheet::Editor(Slot::Line)), cx);
        }
        if let Some(list) = self.page().and_then(|page| page.files_view.list.as_ref()) {
            list.remeasure();
        }
    }

    pub(super) fn review_row_extras(
        &self,
        path: &str,
        old: Option<u32>,
        new: Option<u32>,
        cx: &mut ModelCx<Self>,
    ) -> Vec<Widget> {
        let ends_here = |side: ReviewSide, line: u32| match side {
            ReviewSide::Old => old == Some(line),
            ReviewSide::New => new == Some(line),
        };
        let mut rows = Vec::new();
        if let Some(draft) = self.draft(cx)
            && self.stale_head(&draft).is_none()
            && self.files_head().as_deref() == Some(draft.head.as_str())
        {
            for comment in draft
                .comments
                .iter()
                .filter(|comment| comment.placed && comment.path == path)
                .filter(|comment| ends_here(comment.side, comment.end_line))
            {
                rows.push(self.pending_card(comment, cx));
            }
        }
        let editor = self
            .writes()
            .and_then(|writes| writes.editors.get(&Slot::Line))
            .and_then(|editor| editor.anchor.clone());
        match editor {
            Some(anchor) if anchor.path == path && ends_here(anchor.side, anchor.end_line) => {
                let context = if anchor.start_line == anchor.end_line {
                    format!(
                        "{} · {}",
                        t!("conversation.line", line = anchor.end_line),
                        anchor.path
                    )
                } else {
                    ts!(
                        "review.line_context",
                        start = anchor.start_line,
                        end = anchor.end_line,
                        path = anchor.path.clone()
                    )
                };
                let spec = EditorSpec {
                    context: Some(context),
                    submit: t!("review.add_to_review").into(),
                    aria: t!("review.line_placeholder").into(),
                    cancel: true,
                };
                let element = if self.compact(cx) {
                    let title: SmolStr = t!("review.line_sheet", path = anchor.path.clone()).into();
                    self.editor_sheet(
                        Slot::Line,
                        t!("review.add_review_comment").into(),
                        title,
                        spec,
                        |this, window, cx| this.start_line_comment(window, cx),
                        cx,
                    )
                } else {
                    self.editor_element(&cx.owner(), &Slot::Line, spec, cx)
                        .unwrap_or_else(crate::empty)
                };
                rows.push(
                    material::card(cx)
                        .min_width(crate::scene::fraction(1.))
                        .child(element)
                        .widget(),
                );
            }
            Some(_) => {}
            None => {
                let selected = self
                    .page()
                    .and_then(|page| page.files_view.list.as_ref())
                    .and_then(|list| list.selection.as_ref())
                    .filter(|selection| {
                        selection.file == path && ends_here(selection.side, selection.line_end)
                    })
                    .is_some();
                if selected && self.can_review(cx) {
                    rows.push(crate::diff::list::selection_row(
                        "pr-add-review-comment",
                        t!("review.add_review_comment").into(),
                        self.line_comment_blocked(cx),
                        cx.handler(|this, _, window, cx| this.start_line_comment(window, cx)),
                        cx,
                    ));
                }
            }
        }
        rows
    }

    fn pending_card(
        &self,
        comment: &PullRequestReviewDraftComment,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let compact = self.compact(cx);
        let id = comment.id;
        let slot = Slot::Pending(id);
        let editing = self
            .writes()
            .is_some_and(|writes| writes.editors.contains_key(&slot));
        let body = if editing {
            self.editor_element(
                &cx.owner(),
                &slot,
                EditorSpec {
                    context: None,
                    submit: t!("compose.save").into(),
                    aria: t!("review.edit_pending").into(),
                    cancel: true,
                },
                cx,
            )
        } else {
            let state = self.markdown(&format!("pending-{id}"), &comment.body, cx);
            Some(
                crate::typography::body(
                    MarkdownView::new(&state).compact_headings(true),
                    compact,
                    cx,
                )
                .widget(),
            )
        };
        let text = comment.body.clone();
        let removed = comment.clone();
        let label = ts!(
            "review.pending_label",
            path = comment.path.clone(),
            line = comment.end_line
        );
        kids!(
            material::card(cx)
                .id(ss!("pr-pending-{id}"))
                .role(fuju::Role::Group)
                .aria_label(label)
                .min_width(crate::scene::fraction(1.))
                .margin_y(4.0)
                .font_family(cx.theme().font_family.clone()),
            block()
                .absolute()
                .left(0.)
                .top(6.)
                .bottom(6.)
                .width(2.)
                .pill()
                .background(cx.theme().info),
            kids!(kids!(hstack()
            .gap(8.0)
            .items_center()
            .text_secondary(compact, cx), material::status_chip(
                material::StatusTone::Info,
                t!("review.pending"),
                cx,
            ), fade_text(lines_label(
                comment.start_line,
                comment.end_line,
                comment.side,
            )))
            .spacer(), if !editing => super::detail::icon_action(
                        ss!("pr-pending-edit-{id}"),
                        IconName::Pencil,
                        t!("review.edit_pending"),
                    )
                    .on_activate(cx.handler(
                        move |this, _, window, cx| {
                            this.open_editor(
                                Slot::Pending(id),
                                t!("review.line_placeholder").into(),
                                text.clone(),
                                None,
                                window,
                                cx,
                            )
                        },
                    )), super::detail::icon_action(
                    ss!("pr-pending-remove-{id}"),
                    IconName::Trash,
                    t!("review.remove_pending"),
                )
                .on_activate(cx.handler(
                    move |this, _, window, cx| this.remove_pending(&removed, window, cx),
                ))),
            ..body
        )
        .widget()
    }

    fn remove_pending(
        &mut self,
        comment: &PullRequestReviewDraftComment,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let head = self.draft(cx).map(|draft| draft.head).unwrap_or_default();
        let restore = comment
            .placed
            .then(|| PullRequestReviewDraftEdit::AddComment {
                head,
                revision: comment.revision.clone(),
                path: comment.path.clone(),
                side: comment.side,
                start_line: comment.start_line,
                end_line: comment.end_line,
                body: comment.body.clone(),
            });
        let view = cx.owner();
        self.edit_draft(
            PullRequestReviewDraftEdit::RemoveComment { id: comment.id },
            window,
            cx,
            move |_, result, window, cx| {
                if result.is_err() {
                    return;
                }
                let note = Notification::info(t!("review.removed_toast"));
                let Some(restore) = restore else {
                    window.push_notification(note, cx);
                    return;
                };
                let view = view.clone();
                window.push_notification(
                    note.action(move |_, _, _| {
                        let view = view.clone();
                        let restore = restore.clone();
                        Button::new("pr-pending-undo")
                            .ghost_xs()
                            .label(t!("review.undo"))
                            .on_activate(update_win_cb!(view => |view, window, cx| {
                                view.edit_draft(restore.clone(), window, cx, |_, _, _, _| {})
                            }))
                    }),
                    cx,
                );
            },
        );
    }

    pub(super) fn off_diff_pending(&self, cx: &ClientUi) -> Vec<PullRequestReviewDraftComment> {
        let Some(draft) = self.draft(cx) else {
            return Vec::new();
        };
        let drawn = self.stale_head(&draft).is_none()
            && self.files_head().as_deref() == Some(draft.head.as_str());
        draft
            .comments
            .iter()
            .filter(|comment| !comment.placed || !drawn || !self.pending_drawn(comment))
            .cloned()
            .collect()
    }

    pub(super) fn off_diff_pending_row(
        &self,
        comment: &PullRequestReviewDraftComment,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let id = comment.id;
        let removed = comment.clone();
        let row = material::card_header_row(cx)
            .id(ss!("pr-off-diff-pending-{id}"))
            .text_secondary(false, cx)
            .fg(cx)
            .child(material::status_chip(
                material::StatusTone::Info,
                t!("review.pending"),
                cx,
            ));
        off_diff_row_fields(
            row,
            format!("{}:{}", comment.path, comment.end_line),
            comment.body.lines().next().unwrap_or_default().to_owned(),
            cx,
        )
        .when(!comment.placed, |row| {
            kids!(
                row,
                block()
                    .fixed()
                    .ink(cx.theme().warning_foreground)
                    .child(fade_text(t!("review.line_changed"))),
                super::detail::icon_action(
                    ss!("pr-pending-copy-{id}"),
                    IconName::Copy,
                    t!("conversation.copy_text"),
                )
                .on_activate(clone_move!(text = comment.body => move |_, _, cx| {
                    cx.copy_text(text.clone())
                }))
            )
        })
        .child(
            super::detail::icon_action(
                ss!("pr-pending-off-remove-{id}"),
                IconName::Trash,
                t!("review.remove_pending"),
            )
            .on_activate(
                cx.handler(move |this, _, window, cx| this.remove_pending(&removed, window, cx)),
            ),
        )
        .widget()
    }

    fn pending_drawn(&self, comment: &PullRequestReviewDraftComment) -> bool {
        let Some(page) = self.page() else {
            return false;
        };
        let Some(index) = self
            .files_of()
            .and_then(|files| files.iter().position(|file| file.path == comment.path))
        else {
            return false;
        };
        page.files_view
            .list
            .as_ref()
            .filter(|list| list.layout(index) == crate::diff::list::FileLayout::Rows)
            .and_then(|list| list.files.get(index))
            .is_some_and(|file| {
                file.all_rows.iter().any(|row| match comment.side {
                    ReviewSide::Old => row.old == Some(comment.end_line),
                    ReviewSide::New => row.new == Some(comment.end_line),
                })
            })
    }

    pub(super) fn review_entry(&self, cx: &mut ModelCx<Self>) -> Option<Widget> {
        if self.verdicts().is_empty() || self.draft(cx).is_some() || self.read_only(cx) {
            return None;
        }
        let merged = self.merged(cx);
        let trigger = (!self.compact(cx)).then(|| {
            Button::new("pr-review-entry")
                .ghost_sm()
                .icon(IconName::MessageSquare)
                .label(t!("review.entry"))
                .disabled(merged)
                .when(merged, |button| {
                    button.tooltip(t!("review.merged_disabled", pr = self.noun(cx).pr))
                })
                .on_activate(cx.handler(|this, _, window, cx| this.open_review(window, cx)))
        });
        Some(self.review_popover(trigger, cx))
    }

    pub(super) fn review_bar(
        &self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let compact = self.compact(cx);
        let number = self
            .current
            .as_ref()
            .map(|(_, key)| key.number)
            .unwrap_or_default();
        let id = |part: &str| ss!("pr-review-bar-{number}-{part}");
        let draft = self.draft(cx);
        let shown = draft.as_ref().map(|draft| {
            let count = draft.comments.len();
            let stale = self.stale_head(draft).is_some();
            (count, stale)
        });
        let kept = crate::motion::shown(id("shown"), shown, window, cx)?;
        let (count, stale) = kept.value;
        let summary = if count == 1 {
            ts!("review.bar_one")
        } else if count == 0 {
            ts!("review.bar_summary_only")
        } else {
            ts!("review.bar", count = count)
        };
        let summary = crate::motion::cross_fade_text(id("summary"), summary, window, cx);
        let stale = crate::motion::shown_if(id("stale"), stale, window, cx);
        let finish = Button::new("pr-review-finish")
            .primary_xs()
            .label(t!("review.finish"))
            .on_activate(cx.handler(|this, _, window, cx| this.open_review(window, cx)));
        let bar = kids!(
            material::bar_divider_below(
                material::bar("pr-review-bar", material::Bar::Toolbar, compact, cx),
                cx,
            )
            .aria_label(crate::i18n::counted(
                "pull_requests.review.bar_label_one",
                "pull_requests.review.bar_label",
                count,
            ))
            .items_center()
            .background(cx.theme().muted)
            .text_secondary(compact, cx)
            .fg(cx),
            crate::muted_icon(IconName::MessageSquare, cx),
            block().clip_min().child(summary)
        )
        .when_some(stale, |bar, stale| {
            bar.child(stale.fade(kids!(
                    hstack()
                        .gap(4.0)
                        .items_center()
                        .ink(cx.theme().warning_foreground),
                    Icon::new(IconName::TriangleAlert),
                    fade_text(t!("review.head_changed"))
                )))
        })
        .spacer()
        .child_if(!compact && !kept.leaving(), || {
            Button::new("pr-review-discard")
                .ghost_xs()
                .label(t!("review.discard"))
                .on_activate(cx.handler(|this, _, window, cx| this.confirm_discard(window, cx)))
        })
        .child_if(!kept.leaving(), || self.review_popover(Some(finish), cx));
        Some(kept.fold(bar))
    }

    fn review_popover(&self, trigger: Option<Button>, cx: &mut ModelCx<Self>) -> Widget {
        let view = cx.owner();
        let compact = self.compact(cx);
        let number = self
            .current
            .as_ref()
            .map(|(_, key)| key.number.to_string())
            .unwrap_or_default();
        let popover = Popover::new("pr-review-sheet")
            .anchor(crate::scene::Anchor::TopRight)
            .open(self.sheet_open(&Sheet::Review))
            .on_open_change(clone_move!(view => move |open, window, cx| {
                view.update(cx, |view, cx| {
                    if *open {
                        view.open_review(window, cx);
                    } else {
                        view.open_sheet(None, cx);
                        if let Some(writes) = view.writes_mut() {
                            writes.review.verdict = None;
                        }
                    }
                })
            }));
        popover
            .trigger_opt(trigger)
            .bottom_sheet_if(compact, t!("review.sheet_title", number = number))
            .content(move |_, _, cx| Self::review_sheet(&view, cx))
            .widget()
    }

    pub(super) fn open_review(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if self.sheet_open(&Sheet::Review) {
            return;
        }
        self.open_sheet(Some(Sheet::Review), cx);
        let body = self.draft(cx).map(|draft| draft.body).unwrap_or_default();
        let input = cx.model(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 10)
                .placeholder(t!("review.summary_placeholder"))
        });
        if !body.is_empty() {
            input.update(cx, |input, cx| input.set_value(body, window, cx));
        }
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.save_summary_later(input.clone(), window, cx),
                InputEvent::PressEnter {
                    secondary: true, ..
                } => this.submit_review(window, cx),
                _ => {}
            },
        );
        if let Some(writes) = self.writes_mut() {
            writes.review.summary = Some((input, subscription));
        }
    }

    fn save_summary_later(
        &mut self,
        input: Model<TextareaState>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let task = cx.spawn_in_after(
            window,
            std::time::Duration::from_millis(500),
            move |this, window, cx| {
                let body = input.read(cx).value().to_string();
                if let Some(writes) = this.writes_mut() {
                    writes.review.save = None;
                }
                this.edit_draft(
                    PullRequestReviewDraftEdit::SetBody { body },
                    window,
                    cx,
                    |_, _, _, _| {},
                );
            },
        );
        if let Some(writes) = self.writes_mut() {
            writes.review.save = Some(task);
        }
    }

    fn summary_text(&self, cx: &ClientUi) -> Option<String> {
        self.writes()?
            .review
            .summary
            .as_ref()
            .map(|(input, _)| input.read(cx).value().to_string())
    }

    fn verdict(&self) -> PullRequestReviewVerdict {
        self.writes()
            .and_then(|writes| writes.review.verdict)
            .unwrap_or(PullRequestReviewVerdict::Comment)
    }

    fn submittable(&self, cx: &ClientUi) -> bool {
        let draft = self.draft(cx);
        let verdict = self.verdict();
        let summary = self
            .summary_text(cx)
            .or_else(|| draft.as_ref().map(|draft| draft.body.clone()))
            .unwrap_or_default();
        let comments = draft.as_ref().map_or(0, |draft| draft.comments.len());
        let unplaced = draft
            .as_ref()
            .is_some_and(|draft| draft.comments.iter().any(|comment| !comment.placed));
        let stale = draft
            .as_ref()
            .is_some_and(|draft| self.stale_head(draft).is_some());
        let uncertain = draft.as_ref().is_some_and(|draft| draft.uncertain);
        self.verdicts().contains(&verdict)
            && !unplaced
            && !stale
            && !uncertain
            && !self.busy("review")
            && self.files_head().is_some()
            && (verdict == PullRequestReviewVerdict::Approve
                || !summary.trim().is_empty()
                || comments > 0)
    }

    pub(super) fn submit_review(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if !self.submittable(cx) {
            return;
        }
        let Some(head) = self.files_head() else {
            return;
        };
        let verdict = self.verdict();
        let summary = self.summary_text(cx);
        let held = self.draft(cx).map(|draft| draft.body).unwrap_or_default();
        self.edit_writes(cx, |writes| {
            writes.review.save = None;
            writes.busy.insert("review".into());
        });
        let send = move |this: &mut Self, window: &mut Surface, cx: &mut ModelCx<Self>| {
            if let Some(writes) = this.writes_mut() {
                writes.busy.remove("review");
            }
            this.send_write(
                PullRequestAction::SubmitReview { verdict, head },
                Write::Review(verdict),
                "review".into(),
                window,
                cx,
                |this, result, _, cx| {
                    this.edit_page(cx, |page| match result {
                        PullRequestActionResult::Applied => {
                            page.writes.sheet = None;
                            page.writes.review = ReviewSheet::default();
                        }
                        PullRequestActionResult::Rejected(PullRequestRejection::StaleHead {
                            head,
                        }) => {
                            page.writes.review.stale = Some(head.clone());
                            page.files.expires_at = 0;
                        }
                        _ => {}
                    });
                },
            );
        };
        match summary.filter(|summary| *summary != held) {
            Some(body) => self.edit_draft(
                PullRequestReviewDraftEdit::SetBody { body },
                window,
                cx,
                move |this, result, window, cx| match result {
                    Ok(()) => send(this, window, cx),
                    Err(_) => {
                        if let Some(writes) = this.writes_mut() {
                            writes.busy.remove("review");
                        }
                    }
                },
            ),
            None => send(self, window, cx),
        }
    }

    fn move_to_head(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if let Some(writes) = self.writes_mut() {
            writes.busy.insert("move".into());
        }
        self.edit_draft(
            PullRequestReviewDraftEdit::MoveToHead,
            window,
            cx,
            |this, _, _, cx| {
                this.edit_page(cx, |page| {
                    page.writes.busy.remove("move");
                    page.writes.review.stale = None;
                    page.files.expires_at = 0;
                });
            },
        );
    }

    fn confirm_discard(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let count = self.draft(cx).map_or(0, |draft| draft.comments.len());
        let host_name = self.host_name(cx);
        let view = cx.owner();
        window.confirm_dialog(
            cx,
            crate::overlay::ConfirmSpec::new(
                t!("review.discard_title"),
                crate::tr!(
                    match count {
                        0 => "pull_requests.review.discard_desc_none",
                        1 => "pull_requests.review.discard_desc_one",
                        _ => "pull_requests.review.discard_desc",
                    },
                    count = count,
                    host_name = host_name
                ),
                t!("review.discard_confirm"),
                move |window, cx| {
                    view.update(cx, |view, cx| {
                        if let Some(writes) = view.writes_mut() {
                            writes.sheet = None;
                            writes.review = ReviewSheet::default();
                        }
                        view.edit_draft(
                            PullRequestReviewDraftEdit::Discard,
                            window,
                            cx,
                            |_, _, _, _| {},
                        );
                    });
                    true
                },
            )
            .danger()
            .cancel_text(t!("compose.cancel")),
        );
    }

    fn review_sheet(view: &Model<Self>, cx: &mut ClientUi) -> Widget {
        let this = view.read(cx);
        let compact = this.compact(cx);
        let number = this
            .current
            .as_ref()
            .map(|(_, key)| key.number.to_string())
            .unwrap_or_default();
        let draft = this.draft(cx);
        let verdict = this.verdict();
        let verdicts = this.verdicts();
        let submittable = this.submittable(cx);
        let busy = this.busy("review");
        let moving = this.busy("move");
        let comments = draft.as_ref().map_or(0, |draft| draft.comments.len());
        let unplaced = draft.as_ref().map_or(0, |draft| {
            draft
                .comments
                .iter()
                .filter(|comment| !comment.placed)
                .count()
        });
        let stale = draft
            .as_ref()
            .and_then(|draft| Some((draft.head.clone(), this.stale_head(draft)?)));
        let uncertain = draft.as_ref().is_some_and(|draft| draft.uncertain);
        let url = this.url(cx);
        let summary = this
            .writes()
            .and_then(|writes| writes.review.summary.as_ref())
            .map(|(input, _)| input.clone());
        let caption = if !verdicts.contains(&PullRequestReviewVerdict::Approve) {
            "pull_requests.review.author_only_comment"
        } else {
            match verdict {
                PullRequestReviewVerdict::Comment => "pull_requests.review.caption_comment",
                PullRequestReviewVerdict::Approve => "pull_requests.review.caption_approve",
                PullRequestReviewVerdict::RequestChanges => {
                    "pull_requests.review.caption_request_changes"
                }
            }
        };
        let request_changes = this.capabilities().is_some_and(|host| host.request_changes);
        let segments = offered_verdicts(request_changes)
            .map(|segment| {
                let (id, label) = match segment {
                    PullRequestReviewVerdict::Comment => {
                        ("comment", "pull_requests.review.verdict_comment")
                    }
                    PullRequestReviewVerdict::Approve => {
                        ("approve", "pull_requests.review.verdict_approve")
                    }
                    PullRequestReviewVerdict::RequestChanges => (
                        "request-changes",
                        "pull_requests.review.verdict_request_changes",
                    ),
                };
                let view = view.clone();
                Choice::new(ss!("pr-verdict-{id}"), tr_s!(label))
                    .selected(verdict == segment)
                    .disabled(!verdicts.contains(&segment))
                    .on_select(move |_, cx| {
                        view.update(cx, |view, cx| {
                            if let Some(writes) = view.writes_mut() {
                                writes.review.verdict = Some(segment);
                            }
                            cx.changed();
                        })
                    })
            })
            .collect::<Vec<_>>();
        let notice = |title: Option<String>, body: String, actions: Vec<Widget>, cx: &ClientUi| {
            kids!(vstack()
                .gap(4.0), crate::diff::list::render_notice(
                    match title {
                        Some(title) => format!("{title} {body}"),
                        None => body,
                    },
                    cx,
                ), if !actions.is_empty() => hstack().gap(8.0).children(actions))
            .widget()
        };
        let host_name = view.read(cx).host_name(cx);
        let noun = view.read(cx).noun(cx);
        let stale_notice = stale.map(|(old, new)| {
            let mut actions = vec![
                Button::new("pr-review-move")
                    .outline_xs()
                    .loading(moving)
                    .label(t!("review.move_to_head"))
                    .on_activate(
                        update_win_cb!(view => |view, window, cx| view.move_to_head(window, cx)),
                    )
                    .widget(),
            ];
            if let Some(url) = url.clone() {
                actions.push(
                    super::lifecycle::open_on_host_button("pr-review-open", &host_name, url)
                        .widget(),
                );
            }
            notice(
                Some(ts!("review.stale_title", number = number.clone())),
                ts!(
                    "review.stale_body",
                    old = super::short(&old),
                    new = super::short(&new)
                ),
                actions,
                cx,
            )
        });
        let uncertain_notice = uncertain.then(|| {
            notice(
                None,
                ts!("review.uncertain_notice"),
                vec![
                    Button::new("pr-review-refresh")
                        .ghost_xs()
                        .label(t!("review.refresh"))
                        .on_activate(
                            update_win_cb!(view => |view, window, cx| view.refresh(window, cx)),
                        )
                        .widget(),
                ],
                cx,
            )
        });
        let show_view = view.clone();
        let submit_view = view.clone();
        let discard_view = view.clone();
        kids!(kids!(vstack()
            .id("pr-review-sheet-body")
            .when(!compact, |sheet| sheet.width(440.))
            .when(compact, |sheet| sheet.fill_width())
            .pad(12.0)
            .gap(12.0)
            .font_family(cx.theme().font_family.clone()), if !compact => crate::typography::title(
                    fade_text(t!("review.sheet_title", number = number.clone())),
                    cx,
                ), ..stale_notice, ..uncertain_notice)
            .child_if(comments > 0, || kids!(hstack()
                        .gap(8.0)
                        .items_center()
                        .text_secondary(compact, cx), fade_text(if comments == 1 {
                            ts!("review.pending_count_one")
                        } else {
                            ts!("review.pending_count", count = comments)
                        }), Button::new("pr-review-show")
                                .ghost_xs()
                                .label(t!("review.show"))
                                .on_activate(update_cb!(show_view => |view, cx| {
                                        if let Some(page) = view.page_mut() {
                                            page.tab = Some(super::detail::Tab::Files);
                                            page.files_view.off_diff_open = true;
                                            page.writes.sheet = None;
                                        }
                                        cx.changed();
                                    }))),), ..summary.map(|input| Textarea::new(&input).aria_label(t!("review.summary_label"))), ChoiceGroup::new("pr-verdict")
                    .compact(compact)
                    .choices(segments), crate::typography::secondary(
                tr!(caption, host_name = host_name.clone(), pr = noun.pr.clone()),
                compact,
                cx,
            ), if unplaced > 0 => block()
                        .text_secondary(compact, cx)
                        .ink(cx.theme().warning_foreground)
                        .child(if unplaced == 1 {
                            ts!("review.unplaced_one")
                        } else {
                            ts!("review.unplaced", count = unplaced)
                        }), hstack()
                    .gap(8.0)
                    .items_center()
                    .child_if(compact && draft.is_some(), || Button::new("pr-review-sheet-discard")
                                .ghost_xs()
                                .label(t!("review.discard"))
                                .on_activate(update_win_cb!(discard_view => |view, window, cx| view.confirm_discard(window, cx))),)
                    .spacer()
                    .child(
                        Button::new("pr-review-submit")
                            .primary_sm()
                            .loading(busy)
                            .disabled(!submittable)
                            .label(if busy {
                                t!("review.submitting")
                            } else {
                                t!("review.submit")
                            })
                            .on_activate(update_win_cb!(submit_view => |view, window, cx| view.submit_review(window, cx))),
                    ))
            .widget()
    }

    pub(super) fn pending_review_line(&self, count: usize, cx: &mut ModelCx<Self>) -> Widget {
        {
            kids!(
                hstack()
                    .pad_y(8.0)
                    .gap(8.0)
                    .items_center()
                    .text_secondary(self.compact(cx), cx),
                Icon::new(IconName::MessageSquare),
                fade_text(crate::i18n::counted(
                    "pull_requests.review.pending_line_one",
                    "pull_requests.review.pending_line",
                    count,
                )),
                Button::new("pr-review-line-finish")
                    .ghost_xs()
                    .label(t!("review.finish"))
                    .on_activate(cx.handler(|this, _, window, cx| {
                        this.edit_page(cx, |page| page.tab = Some(super::detail::Tab::Files));
                        this.open_review(window, cx);
                    }))
            )
            .widget()
        }
    }
}

pub(super) fn off_diff_row_fields<E: crate::scene::Container>(
    row: E,
    path_line: String,
    excerpt: String,
    cx: &ClientUi,
) -> E {
    kids!(
        row,
        block()
            .fixed()
            .max_width(220.)
            .clip()
            .mono(cx)
            .child(fade_text(path_line)),
        block().grow_clip().muted_fg(cx).child(fade_text(excerpt))
    )
}

fn offered_verdicts(request_changes: bool) -> impl Iterator<Item = PullRequestReviewVerdict> {
    [
        PullRequestReviewVerdict::Comment,
        PullRequestReviewVerdict::Approve,
        PullRequestReviewVerdict::RequestChanges,
    ]
    .into_iter()
    .filter(move |verdict| *verdict != PullRequestReviewVerdict::RequestChanges || request_changes)
}

use super::*;
use crate::markdown::selection::compact_offset_before;
use crate::markdown::{AnnotationHighlight, AnnotationMark};
use crate::widgets::button::{Button, ButtonVariants as _};
use crate::widgets::input::{InputEvent, Textarea, TextareaState};
use gpui::{Bounds, deferred};
use gpui_base::{Placement, Positioner};
use tcode_core::annotations::{Annotation, assistant_message_numbers, parse_annotations};

pub(in crate::chat) enum TimelineAnnotationEvent {
    Add(Annotation),
    Update {
        index: usize,
        comment: Option<String>,
    },
    Remove(usize),
}

impl gpui::EventEmitter<TimelineAnnotationEvent> for TimelineView {}

pub(super) struct AnnotationDraft {
    pub(super) editing_index: Option<usize>,
    pub(super) entry_id: String,
    pub(super) message_number: Option<usize>,
    pub(super) text: String,
    pub(super) offset: Option<usize>,
    pub(super) anchor: Option<Bounds<Pixels>>,
    pub(super) held: bool,
    pub(super) input: Entity<TextareaState>,
    _subscription: gpui::Subscription,
}

impl TimelineView {
    pub(in crate::chat) fn sync_pending_annotations(
        &mut self,
        annotations: Vec<Annotation>,
        cx: &mut Context<Self>,
    ) {
        if self.pending_annotations == annotations {
            return;
        }
        self.pending_annotations = annotations;
        if self
            .annotation_draft
            .as_ref()
            .is_some_and(|draft| draft.editing_index.is_some())
        {
            self.annotation_draft = None;
        }
        self.sync_annotation_marks(cx);
        cx.notify();
    }

    pub(super) fn sync_annotation_marks(&self, cx: &mut App) {
        let mut by_entry: HashMap<String, Vec<AnnotationMark>> = HashMap::new();
        for (index, annotation) in self.pending_annotations.iter().enumerate() {
            by_entry
                .entry(annotation.entry_id.clone())
                .or_default()
                .push(AnnotationMark {
                    number: index + 1,
                    text: annotation.text.clone(),
                    offset: annotation.offset,
                    kind: AnnotationHighlight::Pending,
                });
        }
        if let Some(draft) = self
            .annotation_draft
            .as_ref()
            .filter(|draft| draft.held && draft.editing_index.is_none())
        {
            by_entry
                .entry(draft.entry_id.clone())
                .or_default()
                .push(AnnotationMark {
                    number: self.pending_annotations.len() + 1,
                    text: draft.text.clone(),
                    offset: draft.offset,
                    kind: AnnotationHighlight::Draft,
                });
        }
        if let Some(flashed) = &self.flashed_annotation {
            by_entry
                .entry(flashed.entry_id.clone())
                .or_default()
                .push(AnnotationMark {
                    number: 0,
                    text: flashed.text.clone(),
                    offset: flashed.offset,
                    kind: AnnotationHighlight::Flash,
                });
        }
        for (entry_id, md) in &self.md_states {
            let marks = by_entry.remove(entry_id).unwrap_or_default();
            md.state
                .update(cx, |state, cx| state.set_annotation_marks(marks, cx));
        }
    }

    fn selected_annotation_target(
        &self,
        cx: &App,
    ) -> Option<(String, Option<usize>, String, Option<usize>)> {
        let store = self.workspace_store.read(cx);
        if store.view_only() || store.native_subagent_readonly_for(self.session_id.as_deref(), cx) {
            return None;
        }
        let selection = self.selection.read(cx);
        if selection.is_selecting() || selection.touch_layout().is_some() {
            return None;
        }
        let (start, end) = selection.span_positions()?;
        if start.entry != end.entry {
            return None;
        }
        let entry_index = start.entry as usize;
        let (entry_id, message_number) = store
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    let entry = timeline.entries.get(entry_index)?;
                    if !matches!(
                        entry.content,
                        EntryContent::Item(ItemContent::AssistantMessage { .. })
                    ) {
                        return None;
                    }
                    let numbers = assistant_message_numbers(&timeline.entries);
                    let number = numbers.get(&entry.id).copied();
                    Some((entry.id.clone(), number))
                },
                cx,
            )
            .flatten()?;
        let root = self.md_states.get(&entry_id)?.state.read(cx).parsed_root();
        let text = root.text_between(&start.position, &end.position);
        let normalized = tcode_core::annotations::normalize_selection_text(&text);
        if normalized.is_empty() {
            return None;
        }
        let offset = Some(compact_offset_before(&root, &start.position));
        Some((entry_id, message_number, normalized, offset))
    }

    pub(super) fn sync_annotation_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .annotation_draft
            .as_ref()
            .is_some_and(|draft| draft.held)
        {
            return;
        }
        let target = self.selected_annotation_target(cx);
        let Some((entry_id, message_number, text, offset)) = target else {
            self.annotation_draft = None;
            return;
        };
        let anchor = self.selection.read(cx).selection_anchor_bounds();
        if let Some(draft) = self.annotation_draft.as_mut()
            && draft.entry_id == entry_id
            && draft.text == text
            && draft.offset == offset
        {
            draft.message_number = message_number;
            if anchor.is_some() {
                draft.anchor = anchor;
            }
            return;
        }
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr_s!("annotations.placeholder"))
                .auto_grow(1, 3)
                .submit_on_enter(true)
        });
        let subscription =
            cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
                InputEvent::Focus | InputEvent::Change => {
                    if let Some(draft) = this.annotation_draft.as_mut()
                        && !draft.held
                    {
                        draft.held = true;
                        this.sync_annotation_marks(cx);
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { shift: false, .. } => {
                    this.commit_annotation_draft(window, cx);
                }
                _ => {}
            });
        self.annotation_draft = Some(AnnotationDraft {
            editing_index: None,
            entry_id,
            message_number,
            text,
            offset,
            anchor,
            held: false,
            input,
            _subscription: subscription,
        });
    }

    pub(in crate::chat) fn edit_pending_annotation(
        &mut self,
        index: usize,
        anchor: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(annotation) = self.pending_annotations.get(index).cloned() else {
            return;
        };
        let initial = annotation.comment.clone().unwrap_or_default();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(initial)
                .placeholder(tr_s!("annotations.placeholder"))
                .auto_grow(1, 3)
                .submit_on_enter(true)
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                this.commit_annotation_draft(window, cx);
            }
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        self.annotation_draft = Some(AnnotationDraft {
            editing_index: Some(index),
            entry_id: annotation.entry_id,
            message_number: None,
            text: annotation.text,
            offset: annotation.offset,
            anchor: Some(anchor),
            held: true,
            input,
            _subscription: subscription,
        });
        self.selection
            .update(cx, |selection, cx| selection.clear(cx));
        self.sync_annotation_marks(cx);
        cx.notify();
    }

    pub(in crate::chat) fn commit_annotation_draft(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.annotation_draft.take() else {
            return;
        };
        let comment = draft.input.read(cx).value().to_string();
        if let Some(index) = draft.editing_index {
            cx.emit(TimelineAnnotationEvent::Update {
                index,
                comment: Some(comment),
            });
        } else if let Some(annotation) = Annotation::new(
            draft.entry_id,
            draft.message_number,
            &draft.text,
            Some(&comment),
            draft.offset,
        ) {
            cx.emit(TimelineAnnotationEvent::Add(annotation));
        }
        self.selection
            .update(cx, |selection, cx| selection.clear(cx));
        self.sync_annotation_marks(cx);
        cx.notify();
    }

    pub(in crate::chat) fn remove_editing_annotation(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self
            .annotation_draft
            .take()
            .and_then(|draft| draft.editing_index)
        else {
            return;
        };
        cx.emit(TimelineAnnotationEvent::Remove(index));
        self.selection
            .update(cx, |selection, cx| selection.clear(cx));
        self.sync_annotation_marks(cx);
        cx.notify();
    }

    pub(in crate::chat) fn discard_annotation_draft(&mut self, cx: &mut Context<Self>) {
        self.annotation_draft = None;
        self.selection
            .update(cx, |selection, cx| selection.clear(cx));
        self.sync_annotation_marks(cx);
        cx.notify();
    }

    pub(in crate::chat) fn locate_annotation(
        &mut self,
        annotation: &Annotation,
        cx: &mut Context<Self>,
    ) {
        if annotation.entry_id.is_empty() {
            return;
        }
        self.locate(&annotation.entry_id, cx);
        let flashed = annotation.clone();
        self.flashed_annotation = Some(flashed.clone());
        self.sync_annotation_marks(cx);
        self.flashed_annotation_unmark = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1_800))
                .await;
            let _ = this.update(cx, |timeline, cx| {
                if timeline.flashed_annotation.as_ref() == Some(&flashed) {
                    timeline.flashed_annotation = None;
                    timeline.sync_annotation_marks(cx);
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(in crate::chat) fn open_annotation_link(
        &mut self,
        user_entry_id: &str,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        if index == 0 {
            return;
        }
        let annotation = self
            .workspace_store
            .read(cx)
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    let entry = timeline
                        .entries
                        .iter()
                        .find(|entry| entry.id == user_entry_id)?;
                    let (text, _, _) = user_content(&entry.content)?;
                    parse_annotations(text).into_iter().nth(index - 1)
                },
                cx,
            )
            .flatten();
        if let Some(annotation) = annotation {
            self.locate_annotation(&annotation, cx);
        }
    }

    pub(super) fn render_annotation_popover(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.sync_annotation_draft(window, cx);
        let live_anchor = self.selection.read(cx).selection_anchor_bounds();
        let draft = self.annotation_draft.as_mut()?;
        if live_anchor.is_some() {
            draft.anchor = live_anchor;
        }
        let held = draft.held;
        let anchor = live_anchor.or(draft.anchor);
        if anchor.is_none() && !held {
            return None;
        }
        let viewport = window.fully_visible_bounds();
        let width = px(320.).min(viewport.size.width - px(16.));
        let anchor =
            anchor.unwrap_or_else(|| Bounds::new(viewport.center(), gpui::size(px(1.), px(1.))));
        let editing_index = draft.editing_index;
        let next_number = editing_index
            .map(|index| index + 1)
            .unwrap_or(self.pending_annotations.len() + 1);
        let input = draft.input.clone();
        let theme = cx.theme().clone();
        let popover = crate::material::overlay_contour(
            h_flex()
                .id("annotation-popover")
                .dbg("annotation-popover")
                .w(width)
                .items_center()
                .gap_1()
                .px_1p5()
                .py_1(),
            cx,
        )
        .rounded(px(18.))
        .on_action(cx.listener(|this, _: &gpui_base::actions::Cancel, _, cx| {
            this.discard_annotation_draft(cx);
        }))
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                if let Some(draft) = this.annotation_draft.as_mut()
                    && !draft.held
                {
                    draft.held = true;
                    this.sync_annotation_marks(cx);
                    cx.notify();
                }
                cx.stop_propagation();
            }),
        )
        .child(
            div()
                .flex_none()
                .min_w(px(18.))
                .h(px(18.))
                .px_1()
                .rounded_full()
                .bg(theme.primary)
                .text_color(theme.primary_foreground)
                .text_xs_tok(cx)
                .center()
                .child(next_number.to_string()),
        )
        .child(
            Button::new("annotation-popover-discard")
                .dbg("annotation-popover-discard")
                .ghost_sm()
                .square()
                .icon(IconName::Close)
                .aria_tooltip(tr_s!(if editing_index.is_some() {
                    "annotations.cancel"
                } else {
                    "annotations.discard"
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.discard_annotation_draft(cx);
                })),
        )
        .when(editing_index.is_some(), |row| {
            row.child(
                Button::new("annotation-popover-remove")
                    .dbg("annotation-popover-remove")
                    .ghost_sm()
                    .square()
                    .icon(IconName::Trash)
                    .aria_tooltip(tr_s!("annotations.remove"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.remove_editing_annotation(cx);
                    })),
            )
        })
        .child(div().flex_1().min_w_0().child(Textarea::new(&input)))
        .child(
            Button::new("annotation-popover-add")
                .dbg("annotation-popover-add")
                .primary()
                .small()
                .square()
                .icon(IconName::Check)
                .aria_tooltip(tr_s!(if editing_index.is_some() {
                    "annotations.save"
                } else {
                    "annotations.add"
                }))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.commit_annotation_draft(window, cx);
                })),
        );
        Some(
            deferred(
                Positioner::side(anchor)
                    .placement(Placement::Top)
                    .boundary(viewport)
                    .offset(px(8.))
                    .occlude()
                    .child(popover),
            )
            .with_priority(gpui_base::POPUP_PRIORITY)
            .into_any_element(),
        )
    }

    pub(in crate::chat) fn render_sent_annotations_pill(
        &self,
        entry_id: &str,
        annotations: &[Annotation],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = annotations.len();
        let label = if count == 1 {
            tr!("annotations.count_one")
        } else {
            tr!("annotations.count_other", count = count)
        };
        let open = self.expanded_sent_annotations.contains(entry_id);
        let toggle_id = entry_id.to_owned();
        let theme = cx.theme().clone();
        let pill = Button::new(ss!("sent-annotations-pill-{entry_id}"))
            .ghost_sm()
            .chip()
            .text_meta_mono(self.window_state.read(cx).compact, cx)
            .icon(IconName::MessageSquare)
            .label(label)
            .tooltip(tr_s!(if open {
                "annotations.hide_list"
            } else {
                "annotations.show_list"
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.expanded_sent_annotations.remove(&toggle_id) {
                    this.expanded_sent_annotations.insert(toggle_id.clone());
                }
                cx.notify();
            }));
        if !open {
            return pill.into_any_element();
        }
        let list = v_flex().w_full().max_w(px(420.)).gap_1().pt_1().children(
            annotations.iter().enumerate().map(|(index, item)| {
                let jump = item.clone();
                h_flex()
                    .w_full()
                    .items_start()
                    .gap_1p5()
                    .p_2()
                    .rounded(crate::material::radius_card(cx))
                    .bg(theme.muted.alpha(0.45))
                    .child(
                        div()
                            .flex_none()
                            .text_xs_tok(cx)
                            .text_color(theme.muted_foreground)
                            .child(format!("{}.", index + 1)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .id(ss!("sent-annotation-quote-{entry_id}-{index}"))
                                    .w_full()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.locate_annotation(&jump, cx);
                                    }))
                                    .child(
                                        div()
                                            .text_xs_tok(cx)
                                            .text_color(theme.muted_foreground)
                                            .child(tr!("annotations.selected_text")),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(theme.foreground)
                                            .line_clamp(3)
                                            .child(item.text.clone()),
                                    ),
                            )
                            .when_some(item.comment.clone(), |col, comment| {
                                col.child(
                                    div()
                                        .text_xs_tok(cx)
                                        .text_color(theme.muted_foreground)
                                        .child(tr!("annotations.user_comment")),
                                )
                                .child(div().text_sm().text_color(theme.foreground).child(comment))
                            }),
                    )
            }),
        );
        v_flex()
            .items_end()
            .gap_0p5()
            .child(pill)
            .child(list)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use crate::chat::tests::*;
    use crate::test_frames::draw_settled;
    use gpui::{
        AppContext as _, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px, size,
    };

    #[gpui::test]
    fn selecting_assistant_text_opens_annotation_popover_and_commits_to_composer(
        cx: &mut TestAppContext,
    ) {
        let thread = ScriptedThread::new(
            cx,
            log_of(&single_assistant_timeline(
                "reply-1",
                "Alpha beta gamma delta epsilon.",
            )),
            0,
            false,
        );
        cx.run_until_parked();
        let store = thread.store.clone();
        let window_state = cx.new(|_| crate::window_state::WindowState::default());
        let window = cx.add_window(|window, cx| {
            crate::chat::ChatView::new(store, window_state, Some(THREAD.to_owned()), window, cx)
        });
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.simulate_resize(size(px(1_024.), px(700.)));
        draw_settled(cx);

        let block = cx
            .debug_bounds("markdown-block-0")
            .expect("assistant message block");
        let start = point(block.left() + px(2.), block.center().y);
        let end = point(block.left() + px(120.), block.center().y);

        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        draw_settled(cx);
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        draw_settled(cx);
        assert!(
            cx.debug_bounds("annotation-popover").is_none(),
            "popover must not appear while still dragging"
        );

        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        draw_settled(cx);
        assert!(
            cx.debug_bounds("annotation-popover").is_some(),
            "popover must appear after selecting assistant text"
        );

        let add = cx
            .debug_bounds("annotation-popover-add")
            .expect("add annotation button");
        cx.simulate_click(add.center(), Modifiers::default());
        draw_settled(cx);
        assert!(
            cx.debug_bounds("annotation-popover").is_none(),
            "popover must close after committing"
        );
        assert!(
            cx.debug_bounds("annotation-tray-chip").is_some(),
            "composer tray chip must appear after adding an annotation"
        );

        let block = cx
            .debug_bounds("markdown-block-0")
            .expect("assistant message block after composer tray appeared");
        let annotated_point = point(block.left() + px(24.), block.center().y);
        cx.simulate_click(annotated_point, Modifiers::default());
        draw_settled(cx);
        assert!(
            cx.debug_bounds("annotation-popover").is_some(),
            "clicking an annotated passage must reopen the annotation popover for editing"
        );
        assert!(
            cx.debug_bounds("annotation-popover-remove").is_some(),
            "editing an existing annotation must offer remove"
        );
        let save = cx
            .debug_bounds("annotation-popover-add")
            .expect("save annotation button");
        cx.simulate_click(save.center(), Modifiers::default());
        draw_settled(cx);
        assert!(
            cx.debug_bounds("annotation-popover").is_none(),
            "popover must close after saving edited annotation"
        );

        let start = point(block.left() + px(2.), block.center().y);
        let end = point(block.left() + px(120.), block.center().y);

        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        draw_settled(cx);
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        draw_settled(cx);
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        draw_settled(cx);
        let discard = cx
            .debug_bounds("annotation-popover-discard")
            .expect("discard annotation button");
        cx.simulate_click(discard.center(), Modifiers::default());
        draw_settled(cx);
        assert!(
            cx.debug_bounds("annotation-popover").is_none(),
            "popover must close after discarding"
        );
    }
}

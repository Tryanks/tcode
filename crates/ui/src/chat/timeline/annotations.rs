use super::*;
use crate::markdown::selection::compact_offset_before;
use crate::markdown::{AnnotationHighlight, AnnotationMark};
use crate::widgets::button::{Button, ButtonVariants as _};
use crate::widgets::input::{InputEvent, Textarea, TextareaState};
use gpui::{Bounds, deferred};
use gpui_base::{Placement, Positioner};
use tcode_core::annotations::{Annotation, assistant_message_numbers, parse_annotations};

pub(in crate::chat) enum TimelineEvent {
    AddAnnotation(Annotation),
}

impl gpui::EventEmitter<TimelineEvent> for TimelineView {}

pub(super) struct AnnotationDraft {
    pub(super) entry_id: String,
    pub(super) message_number: Option<usize>,
    pub(super) text: String,
    pub(super) offset: Option<usize>,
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
        if let Some(draft) = self.annotation_draft.as_ref().filter(|draft| draft.held) {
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
        let selection = self.selection.read(cx);
        let (start, end) = selection.span_positions()?;
        if start.entry != end.entry {
            return None;
        }
        let text = selection.selected_text(cx);
        let normalized = tcode_core::annotations::normalize_selection_text(&text);
        if normalized.is_empty() {
            return None;
        }
        let entry_index = start.entry as usize;
        let (entry_id, message_number) = self
            .workspace_store
            .read(cx)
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
        let offset = self
            .md_states
            .get(&entry_id)
            .map(|md| compact_offset_before(&md.state.read(cx).parsed_root(), &start.position));
        Some((entry_id, message_number, normalized, offset))
    }

    pub(super) fn sync_annotation_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.annotation_draft.as_ref().is_some_and(|draft| draft.held) {
            return;
        }
        let target = self.selected_annotation_target(cx);
        let Some((entry_id, message_number, text, offset)) = target else {
            if self.annotation_draft.take().is_some() {
                self.sync_annotation_marks(cx);
            }
            return;
        };
        if let Some(draft) = self.annotation_draft.as_mut()
            && draft.entry_id == entry_id
            && draft.text == text
            && draft.offset == offset
        {
            draft.message_number = message_number;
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
            entry_id,
            message_number,
            text,
            offset,
            held: false,
            input,
            _subscription: subscription,
        });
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
        if let Some(annotation) = Annotation::new(
            draft.entry_id,
            draft.message_number,
            &draft.text,
            Some(&comment),
            draft.offset,
        ) {
            cx.emit(TimelineEvent::AddAnnotation(annotation));
        }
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
        let draft = self.annotation_draft.as_ref()?;
        let held = draft.held;
        let anchor = self.selection.read(cx).selection_anchor_bounds();
        if anchor.is_none() && !held {
            return None;
        }
        let viewport = window.fully_visible_bounds();
        let width = px(320.).min(viewport.size.width - px(16.));
        let anchor = anchor.unwrap_or_else(|| {
            Bounds::new(viewport.center(), gpui::size(px(1.), px(1.)))
        });
        let next_number = self.pending_annotations.len() + 1;
        let input = draft.input.clone();
        let theme = cx.theme().clone();
        let popover = crate::material::overlay_contour(
            h_flex()
                .id("annotation-popover")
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
                .ghost_sm()
                .square()
                .icon(IconName::Close)
                .aria_tooltip(tr_s!("annotations.discard"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.discard_annotation_draft(cx);
                })),
        )
        .child(div().flex_1().min_w_0().child(Textarea::new(&input)))
        .child(
            Button::new("annotation-popover-add")
                .primary()
                .small()
                .square()
                .icon(IconName::Check)
                .aria_tooltip(tr_s!("annotations.add"))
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
        let list = v_flex()
            .w_full()
            .max_w(px(420.))
            .gap_1()
            .pt_1()
            .children(annotations.iter().enumerate().map(|(index, item)| {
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
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(theme.foreground)
                                        .child(comment),
                                )
                            }),
                    )
            }));
        v_flex()
            .items_end()
            .gap_0p5()
            .child(pill)
            .child(list)
            .into_any_element()
    }
}

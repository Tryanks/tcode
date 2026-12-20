use super::super::*;
use crate::widgets::Popover;
use crate::widgets::button::{Button, ButtonVariants as _};
use crate::widgets::input::{InputEvent, Textarea, TextareaState};
use crate::widgets::scrollbar::Scrollbar;
use gpui::{Anchor, ScrollHandle, Subscription};
use tcode_core::annotations::{Annotation, normalize_comment};

pub(in super::super) fn count_label(count: usize) -> Cow<'static, str> {
    if count == 1 {
        tr!("annotations.count_one")
    } else {
        tr!("annotations.count_other", count = count)
    }
}

pub(in super::super) struct AnnotationEditor {
    pub(in super::super) index: usize,
    pub(in super::super) input: Entity<TextareaState>,
    pub(in super::super) _subscription: Subscription,
}

impl Composer {
    fn annotations_session_key(&self) -> String {
        self.session_id.clone().unwrap_or_default()
    }

    pub(crate) fn pending_annotations(&self) -> &[Annotation] {
        let key = self.session_id.as_deref().unwrap_or("");
        self.pending_annotations
            .get(key)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn add_annotation(&mut self, annotation: Annotation, cx: &mut Context<Self>) {
        let key = self.annotations_session_key();
        self.pending_annotations
            .entry(key)
            .or_default()
            .push(annotation);
        cx.emit(ComposerEvent::AnnotationsChanged);
        cx.notify();
    }

    pub(crate) fn update_annotation_comment(
        &mut self,
        index: usize,
        comment: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let key = self.annotations_session_key();
        let Some(list) = self.pending_annotations.get_mut(&key) else {
            return;
        };
        let Some(item) = list.get_mut(index) else {
            return;
        };
        item.comment = comment.as_deref().and_then(normalize_comment);
        self.annotation_editor = None;
        cx.emit(ComposerEvent::AnnotationsChanged);
        cx.notify();
    }

    pub(crate) fn remove_annotation(&mut self, index: usize, cx: &mut Context<Self>) {
        let key = self.annotations_session_key();
        let Some(list) = self.pending_annotations.get_mut(&key) else {
            return;
        };
        if index >= list.len() {
            return;
        }
        list.remove(index);
        if list.is_empty() {
            self.pending_annotations.remove(&key);
        }
        self.annotation_editor = None;
        cx.emit(ComposerEvent::AnnotationsChanged);
        cx.notify();
    }

    pub(crate) fn clear_annotations(&mut self, cx: &mut Context<Self>) {
        let key = self.annotations_session_key();
        if self.pending_annotations.remove(&key).is_some() {
            self.annotation_editor = None;
            cx.emit(ComposerEvent::AnnotationsChanged);
            cx.notify();
        }
    }

    fn start_editing_annotation(
        &mut self,
        index: usize,
        popover: gpui::WeakEntity<PopoverState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial = self
            .pending_annotations()
            .get(index)
            .and_then(|item| item.comment.clone())
            .unwrap_or_default();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(initial)
                .placeholder(tr_s!("annotations.placeholder"))
                .auto_grow(1, 4)
                .submit_on_enter(true)
        });
        let subscription = cx.subscribe_in(&input, window, move |this, input, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                let text = input.read(cx).value().to_string();
                this.update_annotation_comment(index, Some(text), cx);
                let _ = popover.update(cx, |_, cx| cx.notify());
            }
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        self.annotation_editor = Some(AnnotationEditor {
            index,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub(in super::super) fn render_annotation_chip(
        &self,
        annotations: &[Annotation],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = annotations.len();
        let label = count_label(count);
        let composer = cx.entity();
        let compact = self.compact;
        let trigger = Button::new("annotation-tray-chip")
            .dbg("annotation-tray-chip")
            .motion(&self.button_motion())
            .ghost_sm()
            .chip()
            .text_meta_mono(compact, cx)
            .icon(IconName::MessageSquare)
            .label(label.clone())
            .tooltip(tr_s!("annotations.show_list"));
        let clear = Button::new("annotation-tray-clear")
            .motion(&self.button_motion())
            .ghost_sm()
            .square()
            .icon(IconName::Close)
            .aria_tooltip(tr_s!("annotations.clear_all"))
            .on_click(cx.listener(|this, _, _, cx| this.clear_annotations(cx)));
        let popover = Popover::new("annotation-tray-popover")
            .anchor(Anchor::BottomLeft)
            .bottom_sheet_if(compact, label)
            .trigger(trigger)
            .content(move |_state, window, cx| {
                let state = cx.entity();
                let (items, editor) = composer.read_with(cx, |composer, _| {
                    let editor = composer
                        .annotation_editor
                        .as_ref()
                        .map(|editor| (editor.index, editor.input.clone()));
                    (composer.pending_annotations().to_vec(), editor)
                });
                let scroll = window
                    .use_keyed_state("annotation-tray-scroll", cx, |_, _| ScrollHandle::default())
                    .read(cx)
                    .clone();
                let list = v_flex()
                    .id("annotation-tray-list")
                    .w(px(if compact { 320. } else { 360. }))
                    .max_w(px(420.))
                    .max_h(px(360.))
                    .overflow_y_scroll_area()
                    .track_scroll(&scroll)
                    .p_2()
                    .pr_3()
                    .gap_1p5()
                    .children(items.into_iter().enumerate().map(|(index, item)| {
                        let jump_item = item.clone();
                        let composer_jump = composer.clone();
                        let composer_edit = composer.clone();
                        let composer_save = composer.clone();
                        let composer_cancel = composer.clone();
                        let composer_remove = composer.clone();
                        let state_jump = state.clone();
                        let state_edit = state.clone();
                        let state_save = state.clone();
                        let state_cancel = state.clone();
                        let state_remove = state.clone();
                        let editing = editor
                            .as_ref()
                            .filter(|(edit_ix, _)| *edit_ix == index)
                            .map(|(_, input)| input.clone());
                        let theme = cx.theme().clone();
                        let quote_block = div()
                            .id(ss!("annotation-quote-{index}"))
                            .w_full()
                            .cursor_pointer()
                            .on_click(move |_, window, cx| {
                                let annotation = jump_item.clone();
                                composer_jump.update(cx, |_, cx| {
                                    cx.emit(ComposerEvent::LocateAnnotation(annotation));
                                });
                                state_jump.update(cx, |popover, cx| popover.dismiss(window, cx));
                            })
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
                            );
                        let body = match editing {
                            Some(input) => {
                                let save_input = input.clone();
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(quote_block)
                                    .child(Textarea::new(&input))
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .justify_end()
                                            .child(
                                                Button::new(ss!("annotation-cancel-{index}"))
                                                    .ghost_sm()
                                                    .label(tr!("annotations.cancel"))
                                                    .on_click(move |_, _, cx| {
                                                        composer_cancel.update(cx, |this, cx| {
                                                            this.annotation_editor = None;
                                                            cx.notify();
                                                        });
                                                        state_cancel
                                                            .update(cx, |_, cx| cx.notify());
                                                    }),
                                            )
                                            .child(
                                                Button::new(ss!("annotation-save-{index}"))
                                                    .primary()
                                                    .small()
                                                    .label(tr!("annotations.save"))
                                                    .on_click(move |_, _, cx| {
                                                        let text =
                                                            save_input.read(cx).value().to_string();
                                                        composer_save.update(cx, |this, cx| {
                                                            this.update_annotation_comment(
                                                                index,
                                                                Some(text),
                                                                cx,
                                                            );
                                                        });
                                                        state_save.update(cx, |_, cx| cx.notify());
                                                    }),
                                            ),
                                    )
                            }
                            None => v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(quote_block)
                                .when_some(item.comment.clone(), |col, comment| {
                                    col.child(
                                        div()
                                            .text_xs_tok(cx)
                                            .text_color(theme.muted_foreground)
                                            .child(tr!("annotations.user_comment")),
                                    )
                                    .child(
                                        div().text_sm().text_color(theme.foreground).child(comment),
                                    )
                                }),
                        };
                        let actions = h_flex()
                            .flex_none()
                            .gap_0p5()
                            .child(
                                Button::new(ss!("annotation-edit-{index}"))
                                    .ghost_sm()
                                    .square()
                                    .icon(IconName::Pencil)
                                    .aria_tooltip(tr_s!("annotations.edit"))
                                    .on_click(move |_, window, cx| {
                                        let weak_popover = state_edit.downgrade();
                                        composer_edit.update(cx, |this, cx| {
                                            this.start_editing_annotation(
                                                index,
                                                weak_popover,
                                                window,
                                                cx,
                                            );
                                        });
                                        state_edit.update(cx, |_, cx| cx.notify());
                                    }),
                            )
                            .child(
                                Button::new(ss!("annotation-remove-{index}"))
                                    .ghost_sm()
                                    .square()
                                    .icon(IconName::Trash)
                                    .aria_tooltip(tr_s!("annotations.remove"))
                                    .on_click(move |_, window, cx| {
                                        let empty = composer_remove.update(cx, |this, cx| {
                                            this.remove_annotation(index, cx);
                                            this.pending_annotations().is_empty()
                                        });
                                        if empty {
                                            state_remove.update(cx, |popover, cx| {
                                                popover.dismiss(window, cx)
                                            });
                                        } else {
                                            state_remove.update(cx, |_, cx| cx.notify());
                                        }
                                    }),
                            );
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
                            .child(body)
                            .child(actions)
                    }));
                crate::kids!(
                    div().relative(),
                    list,
                    if !window.is_inspector_picking(cx) => Scrollbar::vertical(&scroll)
                        .id("annotation-tray-scrollbar")
                )
                .into_any_element()
            });
        h_flex()
            .items_center()
            .gap_0p5()
            .rounded(crate::material::radius_card(cx))
            .bg(cx.theme().muted.alpha(0.55))
            .child(popover)
            .child(clear)
            .into_any_element()
    }
}

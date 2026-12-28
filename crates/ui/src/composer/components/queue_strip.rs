use super::super::*;
use crate::motion::drag_ghost;
use crate::widgets::menu::{ContextMenuExt as _, CopyText};
use gpui::{DragMoveEvent, KeystrokeEvent, MouseButton, StyledImage as _, WeakEntity};

crate::tr_scope!("composer.");
pub(in super::super) struct DraggedQueued {
    id: u64,
    label: SharedString,
    compact: bool,
}

pub(in super::super) struct QueueDrag {
    id: u64,
    before: Option<u64>,
    origin: Option<u64>,
    auto_scroll: gpui_base::AutoScroll,
    _escape: Subscription,
}

fn queued_slot(id: u64) -> SharedString {
    format!("queued-{id}").into()
}

impl Composer {
    fn queued_rows(
        &self,
        cx: &App,
    ) -> Option<(
        crate::store::ComposerQueue,
        Vec<tcode_protocol::QueuedMessageStatus>,
    )> {
        let mut queue = self.composer_state(cx).queue.clone()?;
        let deliveries = self
            .workspace_store
            .read(cx)
            .delivery_messages_for(self.session_id.as_deref(), cx);
        let rows = std::mem::take(&mut queue.messages)
            .into_iter()
            .filter(|message| {
                !deliveries.iter().any(|(key, _, failure, acknowledged)| {
                    !acknowledged
                        && failure.is_none()
                        && message.delivery_key.as_deref() == Some(key.as_str())
                })
            })
            .collect();
        Some((queue, rows))
    }

    fn begin_queue_drag(
        composer: WeakEntity<Self>,
        dragged: &DraggedQueued,
        grab: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<drag_ghost::Carried> {
        let escape = {
            let composer = composer.clone();
            cx.intercept_keystrokes(move |event: &KeystrokeEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && composer
                        .update(cx, |this, cx| {
                            let cancelled = this.queue_drag.take().is_some();
                            if cancelled {
                                cx.stop_active_drag(window);
                                cx.notify();
                            }
                            cancelled
                        })
                        .unwrap_or(false)
                {
                    cx.stop_propagation();
                }
            })
        };
        let _ = composer.update(cx, |this, cx| {
            let origin = this.queued_rows(cx).and_then(|(_, rows)| {
                let index = rows.iter().position(|row| row.id == dragged.id)?;
                rows.get(index + 1).map(|row| row.id)
            });
            this.queue_drag = Some(QueueDrag {
                id: dragged.id,
                before: origin,
                origin,
                auto_scroll: Default::default(),
                _escape: escape,
            });
            cx.notify();
        });
        crate::haptics::threshold();
        let (label, compact) = (dragged.label.clone(), dragged.compact);
        drag_ghost::lift(
            queued_slot(dragged.id),
            grab,
            move |lift, _, cx| {
                drag_ghost::lifted(div(), lift)
                    .w_full()
                    .px_1()
                    .py_0p5()
                    .rounded(crate::material::radius_overlay(cx))
                    .bg(cx.theme().list_active)
                    .text_body(compact, cx)
                    .fg(cx)
                    .overflow_hidden()
                    .child(fade_text(label.clone()))
                    .into_any_element()
            },
            window,
            cx,
        )
    }

    fn queue_drag_over(&mut self, over: u64, lower: bool, cx: &mut Context<Self>) {
        let Some(drag) = self.queue_drag.as_ref() else {
            return;
        };
        let mut before = drag.before;
        if over != drag.id {
            let others: Vec<u64> = self
                .queued_rows(cx)
                .map(|(_, rows)| rows)
                .unwrap_or_default()
                .into_iter()
                .map(|row| row.id)
                .filter(|id| *id != drag.id)
                .collect();
            if let Some(index) = others.iter().position(|id| *id == over) {
                before = if lower {
                    others.get(index + 1).copied()
                } else {
                    Some(over)
                };
            }
        }
        let drag = self.queue_drag.as_mut().expect("checked above");
        if drag.before != before {
            crate::haptics::selection();
        }
        if drag.before != before {
            drag.before = before;
            cx.notify();
        }
    }

    fn queue_drag_auto_scroll(
        &mut self,
        event: &DragMoveEvent<DraggedQueued>,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.queue_drag.as_mut() else {
            return;
        };
        let position = event.event.position;
        let delta = (event.bounds.left() <= position.x && position.x <= event.bounds.right())
            .then(|| gpui_base::AutoScroll::compute_delta(position.y, event.bounds))
            .flatten();
        drag.auto_scroll.set(delta, cx, |delta, this, cx| {
            let handle = &this.queue_scroll;
            let max = handle.max_offset().y;
            let mut offset = handle.offset();
            offset.y = (offset.y - delta).clamp(-max, px(0.));
            handle.set_offset(offset);
            cx.notify();
        });
    }

    fn drop_queued_row(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.queue_drag.take() else {
            return;
        };
        cx.notify();
        if drag.before != drag.origin {
            let session_id = self.session_id.clone().unwrap_or_default();
            self.workspace_store.update(cx, |store, _cx| {
                store.move_queued_for(session_id, drag.id, drag.before)
            });
        }
    }

    pub(in super::super) fn render_queue_strip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.queue_drag.is_some() && !cx.has_active_drag() {
            self.queue_drag = None;
        }
        let (can_steer, agent, held, mut queued) = match self.queued_rows(cx) {
            Some((queue, queued)) => (queue.can_steer, queue.agent, queue.held, queued),
            None => (false, "", false, Vec::new()),
        };
        let shown = self.motion.shown(
            self.motion_key("queue-strip"),
            (!queued.is_empty()).then_some(()),
            window,
            cx,
        )?;
        let reorderable = queued.len() > 1 && self.interactive(cx);
        if let Some(drag) = &self.queue_drag
            && let Some(from) = queued.iter().position(|message| message.id == drag.id)
        {
            let message = queued.remove(from);
            let to = drag
                .before
                .and_then(|before| queued.iter().position(|message| message.id == before))
                .unwrap_or(queued.len());
            queued.insert(to, message);
        }

        let this = &*self;
        let rows = queued
            .into_iter()
            .enumerate()
            .map(|(index, message)| (queued_slot(message.id), (index, message)));
        let strip = crate::motion::keyed::keyed_owned(
            &this.motion,
            this.motion_key("queue-rows"),
            crate::motion::keyed::Fold::Down,
            rows.collect::<Vec<_>>(),
            window,
            cx,
            |_, (index, message), window, cx| {
                this.render_queued_row(*index, message, reorderable, can_steer, agent, window, cx)
            },
        )
        .render(v_flex().w_full());
        let held = held.then(|| {
            let cut_off = this
                .workspace_store
                .read(cx)
                .cut_off_for(this.session_id.as_deref())
                .is_some();
            div()
                .w_full()
                .px_2()
                .pb_1()
                .text_xs_tok(cx)
                .muted_fg(cx)
                .child(if cut_off {
                    tr!("cut_off.queue_held")
                } else {
                    tr!("rewind.queue_held")
                })
        });
        let strip = kids!(v_flex().w_full(), ..held, strip);
        Some(super::super::column_fold(
            &shown,
            div()
                .id("queued-messages-scroll")
                .w_full()
                .max_h(px(180.))
                .on_drop(cx.listener(|this, _: &DraggedQueued, _, cx| this.drop_queued_row(cx)))
                .on_drag_move(
                    cx.listener(|this, event: &DragMoveEvent<DraggedQueued>, _, cx| {
                        this.queue_drag_auto_scroll(event, cx)
                    }),
                )
                .overflow_y_scroll_area()
                .track_scroll(&self.queue_scroll)
                .child(strip),
        ))
    }

    fn queued_byline(
        &self,
        id: u64,
        sender: &tcode_core::session::ThreadRef,
        message: &tcode_protocol::QueuedMessageStatus,
        cx: &App,
    ) -> gpui::Div {
        let store = self.workspace_store.read(cx);
        let phrase = match (message.fire_at_unix_secs, message.pending) {
            (Some(at), _) => Some(ts!(
                "queued_from.scheduled",
                time = crate::time::format_moment(
                    store.host_moment_here_secs(at),
                    crate::time::now_local(cx)
                )
            )),
            (None, Some(tcode_protocol::QueuedPending::Joining)) => {
                Some(ts!("queued_from.joining"))
            }
            (None, Some(tcode_protocol::QueuedPending::Unsupported)) => Some(ts!(
                "queued_from.unsupported",
                harness = store.harness_name_for(self.session_id.as_deref(), cx)
            )),
            (None, Some(tcode_protocol::QueuedPending::AfterTurn)) => {
                Some(ts!("queued_from.after_turn"))
            }
            (None, None) => None,
        };
        let thread = sender.thread_id.clone();
        let (title, on_open) = match sender.machine.clone() {
            Some(machine) => {
                let there = crate::machines::machine(&machine, cx);
                let title = there
                    .store
                    .as_ref()
                    .and_then(|store| {
                        store
                            .read(cx)
                            .thread_meta(&thread)
                            .map(|meta| meta.title.clone())
                    })
                    .unwrap_or_else(|| sender.title.clone());
                let on_open = (!there.invisible).then(|| {
                    Box::new(
                        move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                            crate::machines::open_thread(&machine, &thread, None, window, cx);
                        },
                    ) as crate::chat::components::changed_files::ClickHandler
                });
                (title, on_open)
            }
            None => {
                let meta = store.thread_meta(&thread);
                let title = meta.map_or_else(|| sender.title.clone(), |meta| meta.title.clone());
                let conversation = self.workspace_store.clone();
                let thread = tcode_core::mention::MentionRef::thread(thread);
                let on_open = meta.is_some().then(|| {
                    Box::new(
                        move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                            crate::address::open_thread(&thread, Some(&conversation), window, cx);
                        },
                    ) as crate::chat::components::changed_files::ClickHandler
                });
                (title, on_open)
            }
        };
        kids!(
            h_flex()
                .min_w_0()
                .gap_1()
                .items_center()
                .text_xs_tok(cx)
                .text_color(cx.theme().muted_foreground)
                .dbg(format!("queued-from-{id}")),
            crate::chat::components::notices::thread_title(
                format!("queued-from-title-{id}"),
                crate::chat::model::one_line(&title).into(),
                on_open,
                cx,
            ),
            if phrase.is_some() => div().flex_none().child("·"),
            if let Some(phrase) = phrase => div().min_w_0().child(fade_text(phrase))
        )
    }

    fn queued_attachments(
        &self,
        id: u64,
        paths: &[String],
        cx: &App,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        const SHOWN: usize = 3;
        if paths.is_empty() {
            return None;
        }
        let host = self.workspace_store.read(cx).image_host();
        let chips = paths.iter().take(SHOWN).map(|path| {
            let path = PathBuf::from(path);
            if is_image_attachment(&mime_from_path(&path)) {
                return img(crate::store::image_preview(host, path, 18., true))
                    .object_fit(gpui::ObjectFit::Cover)
                    .id("queued-image")
                    .flex_none()
                    .size(px(18.))
                    .rounded(crate::material::radius_chip(cx))
                    .with_fallback(crate::image_viewer::unpreviewed(false, false, cx))
                    .into_any_element();
            }
            let name = super::files::file_name_of(&path);
            kids!(
                h_flex().min_w_0().max_w(px(140.)).gap_0p5().items_center(),
                crate::muted_icon(IconName::File, cx),
                div()
                    .clip_min()
                    .text_meta_mono(self.compact, cx)
                    .muted_fg(cx)
                    .child(fade_text(name))
            )
            .into_any_element()
        });
        let more = paths.len().saturating_sub(SHOWN);
        let names = paths
            .iter()
            .map(|path| super::files::file_name_of(std::path::Path::new(path)))
            .collect::<Vec<_>>()
            .join("\n");
        Some(
            h_flex()
                .id(("queued-attachments", id as usize))
                .dbg(format!("queued-attachments-{id}"))
                .flex_none()
                .gap_1()
                .items_center()
                .aria_label(names)
                .children(chips)
                .when(more > 0, |strip| {
                    strip.child(
                        div()
                            .text_secondary(self.compact, cx)
                            .muted_fg(cx)
                            .child(format!("+{more}")),
                    )
                }),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_queued_row(
        &self,
        index: usize,
        message: &tcode_protocol::QueuedMessageStatus,
        reorderable: bool,
        can_steer: bool,
        agent: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        {
            let message = message.clone();
            let id = message.id;
            let editable = message.editable;
            let label: SharedString = crate::chat::model::one_line(
                &tcode_core::notice::host_notice(&message.text).map_or_else(
                    || tcode_core::mention::strip_mentions(&message.text),
                    |notice| crate::chat::components::disclosure::notice_label(&notice),
                ),
            )
            .into();
            let dragged = (reorderable && editable).then(|| DraggedQueued {
                id,
                label: label.clone(),
                compact: self.compact,
            });
            let scheduled = message.fire_at_unix_secs.is_some();
            let steer_tooltip = if scheduled {
                ts!("send_now")
            } else if can_steer {
                ts!("steer_queued")
            } else {
                ts!("steer_unsupported_tooltip", agent = agent)
            };
            let countdown = message.fire_at_unix_secs.map(|fire_at| {
                crate::widgets::clock::Clock::until(
                    ("queued-countdown", id as usize),
                    self.workspace_store.read(cx).host_moment_here_secs(fire_at),
                    |left| crate::time::format_countdown(left / 1000).into(),
                )
            });
            let row = h_flex()
                .id(("queued-row", id as usize))
                .dbg(format!("queued-row-{id}"))
                .flex_none()
                .w_full()
                .gap_1()
                .items_center()
                .px_1()
                .when(index > 0, |row| {
                    row.pt_1().border_t_1().border_color(cx.theme().border)
                })
                .on_drag_move::<DraggedQueued>(cx.listener(
                    move |this, event: &DragMoveEvent<DraggedQueued>, _, cx| {
                        if event.bounds.contains(&event.event.position) {
                            let lower = event.event.position.y > event.bounds.center().y;
                            this.queue_drag_over(id, lower, cx);
                        }
                    },
                ));
            let composer = cx.entity().downgrade();
            let begin = move |dragged: &DraggedQueued, grab, window: &mut Window, cx: &mut App| {
                Self::begin_queue_drag(composer.clone(), dragged, grab, window, cx)
            };
            let (row, grip) = match dragged {
                Some(dragged) if self.compact => (
                    row,
                    Some(
                        div()
                            .id(("queue-grip", id as usize))
                            .dbg(format!("queue-grip-{id}"))
                            .role(Role::Button)
                            .aria_label(t!("reorder_queued"))
                            .flex_none()
                            .size(px(crate::material::TOUCH_TARGET))
                            .center()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(crate::muted_icon(IconName::GripVertical, cx))
                            .on_drag(dragged, begin),
                    ),
                ),
                Some(dragged) => (row.cursor_grab().on_drag(dragged, begin), None),
                None => (row, None),
            };
            let byline = message
                .sender
                .as_ref()
                .map(|sender| self.queued_byline(id, sender, &message, cx));
            let row = kids!(kids!(row, ..grip, kids!(
                        v_flex().grow_min().overflow_hidden(),
                        ..byline,
                        div()
                            .min_w_0()
                            .text_body(self.compact, cx)
                            .fg(cx)
                            .overflow_hidden()
                            .child(fade_text(label))
                    ), ..self.queued_attachments(id, &message.attachments, cx))
                .when_some(countdown, |row, countdown| {
                    row.child(
                        div()
                            .flex_none()
                            .text_secondary(self.compact, cx)
                            .child(countdown),
                    )
                }), if message.space_held => div()
                            .dbg(format!("queued-held-{id}"))
                            .flex_none()
                            .text_secondary(self.compact, cx)
                            .child(fade_text(tr!("space_policy.queued_held"))), Button::new(("queue-steer", id as usize))
                        .motion(&self.button_motion())
                        .dbg(format!("queue-steer-{id}"))
                        .ghost_xs()
                        .touch(self.compact)
                        .icon(IconName::ArrowUp)
                        .cursor_default()
                        .disabled(!editable || !self.interactive(cx) || (!scheduled && !can_steer))
                        .tooltip(steer_tooltip)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.workspace_store.update(cx, |store, _cx| {
                                store.steer_queued_for(
                                    this.session_id.clone().unwrap_or_default(),
                                    id,
                                )
                            });
                        })), Button::new(("queue-drop", id as usize))
                        .motion(&self.button_motion())
                        .dbg(format!("queue-drop-{id}"))
                        .ghost_xs()
                        .touch(self.compact)
                        .icon(IconName::Undo)
                        .cursor_default()
                        .disabled(!editable || !self.interactive(cx))
                        .tooltip(t!("edit_queued"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.drop_queued_and_refill(id, cx);
                        })))
                .context_menu({
                    let text = message.text.clone();
                    let interactive = editable && self.interactive(cx);
                    move |menu, _, _| {
                        menu.menu(tr_s!("chat.copy_text"), CopyText(text.clone()))
                            .separator()
                            .menu_with_enable(
                                if scheduled {
                                    ts!("send_now")
                                } else {
                                    ts!("steer_queued")
                                },
                                ComposerMenu::QueueSteer(id),
                                interactive && (scheduled || can_steer),
                            )
                            .menu_with_enable(
                                ts!("edit_queued"),
                                ComposerMenu::QueueEdit(id),
                                interactive,
                            )
                            .menu_with_enable(
                                ts!("drop_queued"),
                                ComposerMenu::QueueDrop(id),
                                interactive,
                            )
                    }
                });
            let row = drag_ghost::slot(queued_slot(id), row, window, cx);
            div()
                .w_full()
                .when(index > 0, |gap| gap.pt_1())
                .child(row)
                .into_any_element()
        }
    }
}

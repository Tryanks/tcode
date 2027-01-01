use super::*;
use crate::widgets::input::{Input, InputEvent, InputState};
use tcode_protocol::MessageMark;

#[derive(Clone, Copy)]
pub(super) struct ReadingOrigin {
    turn: usize,
    identity: u64,
    offset: f32,
}

impl ReadingOrigin {
    fn capture(view: &TimelineView, cx: &ClientUi) -> Option<Self> {
        let top = view.list_state.top();
        let row = view.rows.get(top.index)?;
        Some(Self {
            turn: view
                .workspace_store
                .read(cx)
                .absolute_turn_for(view.session_id.as_deref(), row.turn),
            identity: row.identity,
            offset: top.offset,
        })
    }

    pub(super) fn resolve(self, view: &TimelineView, cx: &ClientUi) -> Option<ListPosition> {
        let first = view
            .workspace_store
            .read(cx)
            .absolute_turn_for(view.session_id.as_deref(), 0);
        let index = rows_of_turn(&view.rows, self.turn.checked_sub(first)?)
            .find(|&i| view.rows[i].identity == self.identity)?;
        Some(ListPosition {
            index,
            offset: self.offset,
        })
    }
}

impl TimelineView {
    pub(crate) fn has_directory(&self, cx: &ClientUi) -> bool {
        let store = self.workspace_store.read(cx);
        let session = self.session_id.as_deref();
        store.history_available_for(session)
            || store
                .with_entries_for(
                    session,
                    |timeline| {
                        timeline.entries.iter().any(|entry| {
                            user_content(&entry.content).is_some_and(|(_, status, _)| {
                                status != Some(SteeringStatus::Pending)
                            }) && user_notice(&entry.content).is_none()
                                && matches!(
                                    store.message_source_for(session, &entry.id, cx),
                                    None | Some(crate::store::MessageSource::User(_))
                                )
                        })
                    },
                    cx,
                )
                .unwrap_or(false)
    }

    pub(crate) fn open_directory(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(session) = self.session_id.clone() else {
            return;
        };
        let timeline = cx.owner().downgrade();
        let store = self.workspace_store.clone();
        let legacy = !store
            .read(cx)
            .host_takes(tcode_protocol::BuildVersion::takes_thread_messages);
        let dialog = cx.model(|cx: &mut ModelCx<Directory>| {
            let input = cx.model(|cx| InputState::new(window, cx));
            let subscriptions = vec![
                cx.subscribe(&input, |this, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.load(cx);
                    }
                }),
                cx.observe_in(&store, window, |this, _, window, cx| {
                    if this.pending.is_some() {
                        this.land(window, cx);
                    }
                }),
            ];
            let mut sheet = Directory {
                timeline,
                store,
                session,
                legacy,
                input,
                searching: false,
                messages: Vec::new(),
                current: None,
                total: 0,
                list: RowList::new(0, 120.),
                task: None,
                error: None,
                pending: None,
                _subscriptions: subscriptions,
            };
            sheet.load(cx);
            sheet
        });
        window.open_sheet_dialog(cx, dialog, |builder, sheet, _, _| {
            builder.close_button(false).on_cancel(move |_, _, cx| {
                sheet.update(cx, |sheet, _| sheet.pending = None);
                true
            })
        });
    }

    fn reading_message(&self, messages: &[MessageMark], cx: &ClientUi) -> Option<usize> {
        let list = &self.list_state;
        if let Some(id) = &self.located
            && let Some(mark) = messages.iter().find(|m| &m.entry_id == id)
        {
            return Some(mark.number);
        }
        if self.at_end() {
            return messages.last().map(|m| m.number);
        }
        if self.at_start() {
            return messages.first().map(|m| m.number);
        }
        let bounds = list.viewport();
        let y = bounds.y + bounds.height / 3.;
        let top = list.top().index;
        let reading = (top..self.rows.len())
            .find(|&i| list.bounds_for_item(i).is_some_and(|row| row.bottom() > y))
            .unwrap_or(top);
        let store = self.workspace_store.read(cx);
        let offset = store.absolute_turn_for(self.session_id.as_deref(), 0);
        let turn = self.rows.get(reading)?.turn + offset;
        let here = messages.iter().rev().find(|m| {
            if m.turn != turn {
                return m.turn < turn;
            }
            self.row_of_activity(turn - offset, &m.entry_id, cx)
                .is_some_and(|row| row <= reading)
                || m.entry_id.is_empty()
        });
        here.or(messages.first()).map(|m| m.number)
    }

    fn at_start(&self) -> bool {
        -self.list_state.offset() >= -1. && self.history_placeholder_height == 0.
    }

    pub(super) fn at_end(&self) -> bool {
        self.list_state.following() || self.list_state.limit() + -self.list_state.offset() <= 1.
    }

    pub(super) fn return_to_reading(&mut self, cx: &mut ModelCx<Self>) {
        if let Some(top) = self
            .reading_origin
            .take()
            .and_then(|origin| origin.resolve(self, cx))
        {
            self.located = None;
            self.jump_to_row(top.index, false, cx);
            self.list_state.restore(top);
            self.sync_markdown_residency(Some(top.index), cx);
        }
        cx.changed();
    }
}

struct Directory {
    timeline: WeakModel<TimelineView>,
    store: Model<WorkspaceStore>,
    session: String,
    legacy: bool,
    input: Model<InputState>,
    searching: bool,
    messages: Vec<MessageMark>,
    current: Option<usize>,
    total: usize,
    list: RowList,
    task: Option<Task<()>>,
    pending: Option<usize>,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Directory {
    fn load(&mut self, cx: &mut ModelCx<Self>) {
        self.error = None;
        self.pending = None;
        let query = self.input.read(cx).value().trim().to_owned();
        let store = self.store.clone();
        let session = self.session.clone();
        let legacy = self.legacy;
        self.task = Some(cx.spawn(async move |this, cx| {
            let searching = !query.is_empty();
            if searching {
                cx.clock().sleep(Duration::from_millis(150)).await;
            }
            let result = if legacy {
                store
                    .update(cx, |store, cx| store.thread_turn_marks(&session, cx))
                    .await
                    .map(|turns| {
                        turns
                            .into_iter()
                            .filter(|m| !tcode_core::dual::opens_hand_over(&m.message))
                            .enumerate()
                            .map(|(i, m)| MessageMark {
                                number: i + 1,
                                turn: m.turn,
                                entry_id: String::new(),
                                ts: m.started_at,
                                text: m.message,
                                attachments: 0,
                            })
                            .collect()
                    })
            } else {
                store
                    .update(cx, |store, cx| store.thread_messages(&session, query, cx))
                    .await
            };
            let _ = this.update(cx, |sheet, cx| {
                sheet.task = None;
                match result {
                    Err(message) => sheet.error = Some(message),
                    Ok(messages) => {
                        if !searching {
                            sheet.current = sheet
                                .timeline
                                .upgrade()
                                .and_then(|view| view.read(cx).reading_message(&messages, cx));
                            sheet.total = messages.len();
                        }
                        sheet.list.reset(messages.len());
                        let start = if searching {
                            0
                        } else {
                            sheet.current.unwrap_or(1).saturating_sub(4)
                        };
                        sheet.list.restore(ListPosition {
                            index: start,
                            offset: 0.,
                        });
                        sheet.messages = messages;
                    }
                }
                cx.changed();
            });
        }));
        cx.changed();
    }

    fn land(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(target) = self.pending.and_then(|i| self.messages.get(i)) else {
            return;
        };
        let Some(view) = self
            .timeline
            .upgrade()
            .filter(|v| v.read(cx).session_id.as_ref() == Some(&self.session))
        else {
            self.close(window, cx);
            return;
        };
        let store = self.store.read(cx);
        let session = Some(self.session.as_str());
        let first = store.absolute_turn_for(session, 0);
        let row = view.update(cx, |timeline, cx| {
            if timeline.timeline_stale {
                timeline.sync_markdown_states(cx);
            }
            let turn = target.turn.checked_sub(first)?;
            if self.legacy {
                rows_of_turn(&timeline.rows, turn).next()
            } else {
                timeline.row_of_activity(turn, &target.entry_id, cx)
            }
        });
        if let Some(row) = row {
            view.update(cx, |timeline, cx| {
                if timeline.reading_origin.is_none() && !timeline.at_end() {
                    timeline.reading_origin = ReadingOrigin::capture(timeline, cx);
                }
                timeline.jump_to_row(row, false, cx);
                timeline.sync_markdown_residency(Some(row), cx);
                if self.legacy {
                    timeline.highlighted_turn = Some(target.turn);
                } else {
                    timeline.point_out(target.entry_id.clone(), cx);
                }
                cx.changed();
            });
            self.close(window, cx);
            return;
        }
        let store = self.store.read(cx);
        if target.turn > first || !store.history_available_for(session) {
            self.error = Some(tr_s!("chat.directory_missing"));
        } else if let Some(message) = store.history_error_for(session) {
            self.error = Some(message.to_owned());
        } else if !store.history_loading_for(session) {
            self.store.update(cx, |store, cx| {
                store.load_earlier_history(&self.session, cx)
            });
            if !self.store.read(cx).history_loading_for(session) {
                self.error = Some(tr_s!("chat.directory_missing"));
            }
        }
        if self.error.is_some() {
            self.pending = None;
        }
        cx.changed();
    }

    fn close(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.pending = None;
        window.close_dialog(cx);
    }

    fn row(&self, index: usize, cx: &mut ModelCx<Self>) -> Widget {
        let m = &self.messages[index];
        let current = Some(m.number) == self.current;
        let label = if m.text.is_empty() {
            tr_s!("chat.directory_attachments", count = m.attachments)
        } else {
            m.text.clone()
        };
        let time = if current {
            tr_s!("chat.directory_here")
        } else {
            m.ts.and_then(|at| chrono::DateTime::from_timestamp_millis(at as i64))
                .map(|at| {
                    let local = at.with_timezone(&chrono::Local);
                    let fmt = if local.date_naive() == crate::time::now_local(cx).date_naive() {
                        "%H:%M"
                    } else {
                        "%m-%d %H:%M"
                    };
                    local.format(fmt).to_string()
                })
                .unwrap_or_default()
        };
        crate::material::selectable_row_two_line(
            crate::material::accessible_clickable(
                hstack().fill_width(),
                ("message-mark", m.number),
                Role::Button,
                format!("{} {label} {time}", m.number),
                cx,
            )
            .dbg(format!("message-mark-{}", m.number)),
            current,
            true,
            cx,
        )
        .gap(8.0)
        .child(
            block()
                .fixed()
                .text_secondary(true, cx)
                .child(m.number.to_string()),
        )
        .child(
            block()
                .grow_clip()
                .text_body(true, cx)
                .line_clamp(2)
                .child(label),
        )
        .child(block().fixed().text_secondary(true, cx).child(time))
        .on_activate(cx.handler(move |this, _, window, cx| {
            this.pending = Some(index);
            this.land(window, cx)
        }))
        .widget()
    }
}

impl Component for Directory {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let title = if self.legacy {
            tr!("chat.turn_directory")
        } else {
            tr!("chat.message_directory")
        };
        let busy = self.task.is_some() || self.pending.is_some();
        let header = hstack()
            .fill_width()
            .items_center()
            .gap(4.0)
            .map_view(|row| {
                if self.searching {
                    row.child(
                        block().grow_min().child(
                            Input::new(&self.input).placeholder(tr!("chat.directory_search")),
                        ),
                    )
                } else {
                    row.child(block().grow_min().text_title(cx).child(fade_text(title)))
                        .when_some(self.current, |row, n| {
                            row.child(
                                block()
                                    .text_secondary(true, cx)
                                    .child(format!("{n} / {}", self.total)),
                            )
                        })
                        .when(
                            !self.legacy && self.total > 0 && self.pending.is_none(),
                            |row| {
                                row.child(
                                    crate::material::toolbar_icon_button(
                                        "directory-search",
                                        IconName::Search,
                                        tr_s!("chat.directory_search"),
                                        true,
                                    )
                                    .dbg("directory-search")
                                    .on_activate(cx.handler(|this, _, window, cx| {
                                        this.searching = true;
                                        this.input.update(cx, |input, cx| input.focus(window, cx));
                                        cx.changed()
                                    })),
                                )
                            },
                        )
                }
            })
            .child(
                crate::material::toolbar_icon_button(
                    "directory-close",
                    IconName::Close,
                    tr_s!("chat.directory_close"),
                    true,
                )
                .on_activate(cx.handler(|this, _, window, cx| this.close(window, cx))),
            );
        let body = if let Some(message) = &self.error {
            vstack()
                .gap(8.0)
                .items_center()
                .child(message.clone())
                .child(
                    Button::new("directory-retry")
                        .outline()
                        .touch(true)
                        .label(tr!("chat.directory_retry"))
                        .on_activate(cx.handler(|this, _, _, cx| this.load(cx))),
                )
                .widget()
        } else if busy || self.messages.is_empty() {
            block()
                .pad_y(16.0)
                .text_secondary(true, cx)
                .child(if busy {
                    tr!("chat.directory_loading")
                } else {
                    tr!("chat.directory_empty")
                })
                .widget()
        } else {
            let height =
                crate::material::selectable_row_two_line_height(true) * self.messages.len() as f32;
            let list = list(
                self.list.clone(),
                cx.processor(|this, index, _, cx| this.row(index, cx)),
            )
            .fill();
            crate::scroll::page_viewport(
                "message-directory-list",
                &self.list,
                block()
                    .id("message-directory-rows")
                    .role(Role::ListBox)
                    .fill_width()
                    .height(height.min(window.viewport_size().height * 0.55))
                    .min_height(0.0)
                    .child(list),
            )
            .widget()
        };
        vstack()
            .fill_width()
            .min_height(0.0)
            .gap(4.0)
            .child(header)
            .child(body)
    }
}

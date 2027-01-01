use super::*;
use crate::chat::components::callback_card::{
    Body, Brief, CallbackRequest, Fold, MessageCard, Overflow, Sender, Tile, callback_body,
    message_card,
};
use crate::chat::components::disclosure::{callback_kind, notice_label};
use crate::chat::components::notices::{self, ACTOR, Activity, Actor};
use crate::chat::model::{
    ControlWake, control_wake, format_local_time, notice_keys, one_line, received_key,
    user_content, user_notice,
};
use crate::material::{StatusTone, event_card};
use crate::store::MessageSource;
use std::rc::Rc;
use tcode_core::control::WatchEvent;
use tcode_core::notice::{CallbackEvent, HostNotice, OrchestrateCallback};
use tcode_core::session::DeliveryHow;

pub(in crate::chat) struct Named {
    pub(in crate::chat) title: SmolStr,
    pub(in crate::chat) machine: Option<String>,
    pub(in crate::chat) on_open: Option<event_card::Toggle>,
    pub(in crate::chat) glyph: Option<Icon>,
    pub(in crate::chat) known: bool,
}

pub(in crate::chat) fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

fn titled(known: Option<&str>, fallback: Option<&str>) -> Option<String> {
    known
        .map(one_line)
        .filter(|title| !title.is_empty())
        .or_else(|| fallback.map(one_line).filter(|title| !title.is_empty()))
}

fn pull_request_states(detail: &str) -> String {
    crate::i18n::join_list(detail.split(", ").map(|part| {
        let Some((number, state)) = part
            .split_once(' ')
            .filter(|(number, _)| number.starts_with('#'))
        else {
            return part.to_owned();
        };
        let key = match state {
            "open" => "pull_requests.state_open_lower",
            "closed" => "pull_requests.state_closed_lower",
            "merged" => "pull_requests.state_merged_lower",
            "unread" => return number.to_owned(),
            _ => return part.to_owned(),
        };
        format!("{number} {}", tr_s!(key))
    }))
}

fn toggle(turn: usize, key: String, cx: &mut ModelCx<TimelineView>) -> event_card::Toggle {
    Rc::new(cx.handler(move |this, _: &Activation, _, cx| {
        this.toggle_expanded(turn, &key, cx);
    }))
}

impl TimelineView {
    /// What the card under `key` last measured of its clamped body, and the
    /// way it tells the timeline when a drawing finds that changed.
    fn overflow(&self, turn: usize, key: &str, cx: &mut ModelCx<Self>) -> Overflow {
        let view = cx.owner().downgrade();
        let noted = key.to_owned();
        Overflow {
            known: self.overflowing.contains(key),
            note: Rc::new(move |over, cx| {
                let (view, key) = (view.clone(), noted.clone());
                cx.defer(move |cx| {
                    view.update(cx, |this, cx| this.note_overflow(turn, &key, over, cx))
                        .ok();
                });
            }),
        }
    }

    pub(in crate::chat) fn named_thread(
        &self,
        id: &str,
        machine: Option<&str>,
        fallback: Option<&str>,
        cx: &ClientUi,
    ) -> Named {
        if let Some(machine) = machine {
            let machine = crate::machines::machine(machine, cx);
            let there = machine.store.as_ref().map(|store| store.read(cx));
            let meta = there.and_then(|store| store.thread_meta(id));
            let glyph = there.zip(meta).map(|(store, meta)| {
                crate::provider_card::profile_glyph(
                    store,
                    meta.provider,
                    meta.profile_id.as_deref(),
                )
            });
            let title = titled(meta.map(|meta| meta.title.as_str()), fallback)
                .unwrap_or_else(|| tr_s!("chat.unknown_thread"));
            let on_open = (!machine.invisible).then(|| {
                let (machine, thread) = (machine.id.clone(), id.to_owned());
                Rc::new(
                    move |_: &Activation, window: &mut Surface, cx: &mut ClientUi| {
                        crate::machines::open_thread(&machine, &thread, None, window, cx);
                    },
                ) as event_card::Toggle
            });
            return Named {
                title: title.into(),
                machine: Some(machine.name),
                on_open,
                glyph,
                known: meta.is_some(),
            };
        }
        let store = self.workspace_store.read(cx);
        let meta = store
            .thread_meta(id)
            .or_else(|| store.archived_sessions().iter().find(|meta| meta.id == id));
        let glyph = meta.map(|meta| {
            crate::provider_card::profile_glyph(store, meta.provider, meta.profile_id.as_deref())
        });
        let title = titled(meta.map(|meta| meta.title.as_str()), fallback)
            .unwrap_or_else(|| tr_s!("chat.deleted_thread", id = short_id(id)));
        let on_open = meta.is_some().then(|| {
            let thread = tcode_core::mention::MentionRef::thread(id);
            let conversation = self.workspace_store.clone();
            Rc::new(
                move |_: &Activation, window: &mut Surface, cx: &mut ClientUi| {
                    crate::address::open_thread(&thread, Some(&conversation), window, cx);
                },
            ) as event_card::Toggle
        });
        Named {
            title: title.into(),
            machine: None,
            on_open,
            glyph,
            known: meta.is_some(),
        }
    }

    pub(in crate::chat) fn received(
        &self,
        turn: usize,
        key: &str,
        label: String,
        text: &str,
        cx: &mut ModelCx<Self>,
    ) -> event_card::Received {
        let key = received_key(key);
        event_card::Received {
            expanded: self.expanded.contains(&key),
            on_toggle: toggle(turn, key.clone(), cx),
            key,
            label: label.into(),
            text: text.to_owned().into(),
            on_copy: None,
        }
    }

    pub(super) fn hand_over_brief(
        &self,
        (turn, key, cwd): (usize, &str, &Path),
        note: &str,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Brief {
        Brief {
            body: Body::Markdown {
                state: self.keyed_markdown(format!("{key}-markdown"), note, window, cx),
                image_host: self.workspace_store.read(cx).image_host(),
                cwd: cwd.to_path_buf(),
                text: note.to_owned(),
            },
            expanded: self.expanded.contains(key),
            on_expand: toggle(turn, key.to_owned(), cx),
            overflow: self.overflow(turn, key, cx),
            key: key.to_owned(),
        }
    }

    pub(in crate::chat) fn image_openers(
        &self,
        attachments: &[String],
        cx: &mut ModelCx<Self>,
    ) -> Vec<components::bubble::ClickHandler> {
        let image_host = self.workspace_store.read(cx).image_host();
        attachments
            .iter()
            .filter(|path| components::bubble::is_image_path(path))
            .map(|path| {
                let path = PathBuf::from(path);
                let title = path
                    .file_name()
                    .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy())
                    .into_owned();
                Box::new(cx.handler(move |_, _, window, cx| {
                    crate::image_viewer::open(
                        crate::image_viewer::ViewerSource::original(
                            image_host,
                            tcode_protocol::OriginalTarget::File { path: path.clone() },
                            crate::store::image_preview(image_host, path.clone(), 120., true),
                        ),
                        title.clone(),
                        window,
                        cx,
                    );
                })) as components::bubble::ClickHandler
            })
            .collect()
    }

    pub(in crate::chat) fn attachment_strip(
        &self,
        key: &str,
        attachments: &[String],
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        if attachments.is_empty() {
            return None;
        }
        let images = self.image_openers(attachments, cx);
        let image_host = self.workspace_store.read(cx).image_host();
        let (thumbnails, files) = components::bubble::attachment_strip(
            key,
            attachments,
            images,
            image_host,
            false,
            &self.motion,
            cx,
        );
        Some(kids!(vstack().fill_width().gap(8.0), ..thumbnails, ..files).widget())
    }

    pub(in crate::chat) fn keyed_markdown(
        &self,
        key: String,
        text: &str,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Model<crate::markdown::MarkdownState> {
        let mut created = false;
        let state = window.local(SmolStr::from(key), cx, |_, cx| {
            created = true;
            crate::markdown::MarkdownState::new(text, cx)
        });
        if created {
            self.watch_quotes(&state, cx).detach();
        }
        state.update(cx, |state, cx| state.set_text(text, cx));
        state
    }

    fn receiver_phrase(
        &self,
        entry: &TimelineEntry,
        steering: Option<SteeringStatus>,
        cx: &ClientUi,
    ) -> SmolStr {
        if steering == Some(SteeringStatus::Pending) {
            return tr!("chat.delivery.steering").into_owned().into();
        }
        let delivery = self.workspace_store.read(cx).message_delivery_for(
            self.session_id.as_deref(),
            &entry.id,
            cx,
        );
        let said = match delivery {
            Some(delivery) => match delivery.how {
                DeliveryHow::Steered => tr_s!("chat.delivery.steered"),
                DeliveryHow::Started => tr_s!("chat.delivery.started"),
                DeliveryHow::AfterTurn => match delivery.sent_at.zip(entry.ts) {
                    Some((sent, at)) if at.saturating_sub(sent) >= 60_000 => tr_s!(
                        "chat.delivery.after_turn",
                        wait = crate::time::format_span(at.saturating_sub(sent) / 1000)
                    ),
                    _ => tr_s!("chat.delivery.after_queue"),
                },
                DeliveryHow::Scheduled => tr_s!("chat.delivery.scheduled"),
            },
            None if steering.is_some() => tr_s!("chat.delivery.steered"),
            None => tr_s!("chat.delivery.started"),
        };
        said.into()
    }

    pub(super) fn compose_user_entry(
        &self,
        (turn, entry, cwd, pinned): (usize, &TimelineEntry, &Path, bool),
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let (text, steering, attachments) = user_content(&entry.content).expect("a user entry");
        if let Some(notice) = user_notice(&entry.content) {
            return self.compose_notice(turn, entry, (text, steering, cwd), &notice, window, cx);
        }
        let source = self.workspace_store.read(cx).message_source_for(
            self.session_id.as_deref(),
            &entry.id,
            cx,
        );
        match source {
            None | Some(MessageSource::User(_)) => self.compose_user(
                (turn, &entry.id, text, cwd, attachments, steering, pinned),
                window,
                cx,
            ),
            Some(source) => self.compose_thread_message(
                turn,
                entry,
                (text, steering, attachments, cwd),
                source,
                window,
                cx,
            ),
        }
    }

    fn compose_notice(
        &self,
        turn: usize,
        entry: &TimelineEntry,
        (text, steering, cwd): (&str, Option<SteeringStatus>, &Path),
        notice: &HostNotice,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let keys = notice_keys(notice, &entry.id);
        let delivery = self.receiver_phrase(entry, steering, cx);
        match notice {
            HostNotice::Orchestrate(callbacks) => {
                let count = callbacks.len();
                let cards = callbacks.iter().enumerate().map(|(index, callback)| {
                    let received = (index + 1 == count).then(|| {
                        let label = if count > 1 {
                            tr_s!("chat.received_text_merged", count = count)
                        } else {
                            tr_s!("chat.received_text")
                        };
                        self.received(turn, &keys[index], label, text, cx)
                    });
                    self.compose_callback_card(
                        (turn, entry, keys[index].clone()),
                        callback,
                        (delivery.clone(), received),
                        window,
                        cx,
                    )
                });
                let cards: Vec<Widget> = cards.collect();
                vstack().fill_width().gap(8.0).children(cards).widget()
            }
            HostNotice::PullRequest { number, notice } => self.compose_pull_request_update(
                (turn, entry, keys[0].clone(), Some(delivery)),
                (*number, notice),
                text,
                cx,
            ),
            HostNotice::HandOver { note, .. } => {
                let key = keys[0].clone();
                let received = self.received(turn, &key, tr_s!("chat.received_text"), text, cx);
                let brief = note
                    .as_deref()
                    .map(|note| self.hand_over_brief((turn, &key, cwd), note, window, cx));
                notices::relay_handoff(
                    &entry.id,
                    notices::Relay {
                        from: None,
                        to: notices::Capsule {
                            glyph: Some(Icon::new(IconName::ArrowRightLeft)),
                            label: notice_label(notice),
                            role: None,
                            back: None,
                        },
                        lines: Vec::new(),
                        brief,
                        received: Some(received),
                        rest: None,
                    },
                    &self.motion,
                )
            }
            HostNotice::ReportReminder => {
                let key = keys[0].clone();
                let received = self.received(turn, &key, tr_s!("chat.received_text"), text, cx);
                notices::activity_line(
                    Activity {
                        key,
                        icon: IconName::Bell,
                        tone: None,
                        actor: None,
                        sentence: notice_label(notice),
                        detail: None,
                        at: entry.ts.map(|at| format_local_time(at).into()),
                        open: None,
                        received: Some(received),
                    },
                    &self.motion,
                )
            }
            HostNotice::Control(messages) => {
                let count = messages.len();
                let rows: Vec<Widget> = messages
                    .iter()
                    .enumerate()
                    .map(|(index, message)| {
                        let received = (index + 1 == count).then(|| {
                            let label = if count > 1 {
                                tr_s!("chat.received_text_merged", count = count)
                            } else {
                                tr_s!("chat.received_text")
                            };
                            self.received(turn, &keys[index], label, text, cx)
                        });
                        self.compose_watch_wake(
                            (turn, entry, keys[index].clone()),
                            message,
                            (delivery.clone(), received),
                            window,
                            cx,
                        )
                    })
                    .collect();
                vstack().fill_width().gap(8.0).children(rows).widget()
            }
        }
    }

    fn compose_thread_message(
        &self,
        turn: usize,
        entry: &TimelineEntry,
        (text, steering, attachments, cwd): (&str, Option<SteeringStatus>, &[String], &Path),
        source: MessageSource,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let key = format!("message-{}", entry.id);
        let (body, footer) = tcode_core::notice::split_brief(text);
        let (named, tile, kind) = match &source {
            MessageSource::Thread(sender) | MessageSource::Lead(sender) => {
                let named = self.named_thread(
                    &sender.thread_id,
                    sender.machine.as_deref(),
                    Some(&sender.title),
                    cx,
                );
                let brief = matches!(source, MessageSource::Lead(_)) || footer.is_some();
                let tile = match named.glyph.clone() {
                    Some(glyph) => Tile::Glyph(Box::new(glyph)),
                    None => Tile::Icon(IconName::MessageSquare),
                };
                let kind = if brief {
                    tr_s!("chat.message_kind.brief")
                } else {
                    tr_s!("chat.message_kind.message")
                };
                (named, tile, kind)
            }
            MessageSource::Tcode => (
                Named {
                    title: "Tcode".into(),
                    machine: None,
                    on_open: None,
                    glyph: None,
                    known: true,
                },
                Tile::Icon(IconName::Info),
                tr_s!("chat.message_kind.message"),
            ),
            MessageSource::UnknownThread | MessageSource::User(_) => (
                Named {
                    title: tr!("chat.unknown_thread").into_owned().into(),
                    machine: None,
                    on_open: None,
                    glyph: None,
                    known: false,
                },
                Tile::Icon(IconName::MessageSquare),
                tr_s!("chat.message_kind.message"),
            ),
        };
        let state = (!body.trim().is_empty())
            .then(|| self.keyed_markdown(format!("{key}-markdown"), body.trim_end(), window, cx));
        let image_host = self.workspace_store.read(cx).image_host();
        let fold = footer.map(|footer| {
            let fold_key = format!("{key}-footer");
            Fold {
                expanded: self.expanded.contains(&fold_key),
                on_toggle: toggle(turn, fold_key.clone(), cx),
                key: fold_key,
                label: tr!("chat.brief_footer").into_owned().into(),
                text: footer.to_owned().into(),
            }
        });
        let delivery = self.receiver_phrase(entry, steering, cx);
        message_card(MessageCard {
            sender: Sender {
                tile,
                title: named.title,
                machine: named.machine,
                on_open: named.on_open,
            },
            kind: kind.into(),
            delivery: Some(delivery),
            at: entry.ts.map(|at| format_local_time(at).into()),
            chip: None,
            body: state.map(|state| Body::Markdown {
                state,
                image_host,
                cwd: cwd.to_path_buf(),
                text: body.trim_end().to_owned(),
            }),
            attachments: self.attachment_strip(&entry.id, attachments, cx),
            fold,
            received: None,
            request: None,
            expanded: self.expanded.contains(&key),
            on_expand: toggle(turn, key.clone(), cx),
            overflow: self.overflow(turn, &key, cx),
            motion: self.motion.clone(),
            key,
        })
    }

    fn compose_callback_card(
        &self,
        (turn, entry, key): (usize, &TimelineEntry, String),
        callback: &OrchestrateCallback,
        (delivery, received): (SmolStr, Option<event_card::Received>),
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let request = self.callback_request(turn, &key, callback, window, cx);
        let named = self.named_thread(
            &callback.child_id,
            callback.machine.as_deref(),
            Some(&callback.title),
            cx,
        );
        let origin = ss!("callback-{key}");
        let beside = callback.machine.is_none() && named.known;
        let on_open = if beside {
            let store = self.workspace_store.clone();
            let host = self.agent_host(cx);
            let origin = origin.clone();
            let child = callback.child_id.clone();
            Some(Rc::new(
                move |_: &Activation, window: &mut Surface, cx: &mut ClientUi| {
                    crate::agents_panel::open_agent(
                        &store,
                        child.clone(),
                        host.clone(),
                        Some(origin.clone()),
                        window,
                        cx,
                    )
                },
            ) as event_card::Toggle)
        } else {
            named.on_open
        };
        let pending = matches!(
            request,
            Some(CallbackRequest::Approval { .. } | CallbackRequest::Question(_))
        );
        let chip = match &callback.event {
            CallbackEvent::Approval if pending => {
                Some((StatusTone::Warning, tr_s!("chat.callback_card.approval")))
            }
            CallbackEvent::Question if pending => {
                Some((StatusTone::Warning, tr_s!("chat.callback_card.question")))
            }
            CallbackEvent::Ended(state) if state == "failed" => {
                Some((StatusTone::Danger, tr_s!("chat.callback_card.failed")))
            }
            CallbackEvent::Ended(state) if state == "unreported" => {
                Some((StatusTone::Warning, tr_s!("chat.callback_card.no_report")))
            }
            _ => None,
        };
        let body = callback_body(callback).map(|text| match &callback.event {
            CallbackEvent::Approval => Body::Inline {
                state: self.keyed_markdown(format!("{key}-body"), &text, window, cx),
                image_host: self.workspace_store.read(cx).image_host(),
                text,
            },
            _ => Body::Text(text),
        });
        let tile = match named.glyph {
            Some(glyph) => Tile::Glyph(Box::new(glyph)),
            None => Tile::Icon(IconName::Bot),
        };
        let card = message_card(MessageCard {
            sender: Sender {
                tile,
                title: named.title,
                machine: named.machine,
                on_open,
            },
            kind: callback_kind(&callback.event).into_owned().into(),
            delivery: Some(delivery),
            at: entry.ts.map(|at| format_local_time(at).into()),
            chip: chip.map(|(tone, label)| (tone, label.into())),
            body,
            attachments: None,
            fold: None,
            received,
            request,
            expanded: self.expanded.contains(&key),
            on_expand: toggle(turn, key.clone(), cx),
            overflow: self.overflow(turn, &key, cx),
            motion: self.motion.clone(),
            key,
        });
        if beside {
            self.side_origins
                .mark(origin, event_card::RADIUS, card)
                .widget()
        } else {
            card
        }
    }

    fn compose_watch_wake(
        &self,
        (turn, entry, key): (usize, &TimelineEntry, String),
        message: &str,
        (delivery, received): (SmolStr, Option<event_card::Received>),
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let at: Option<SmolStr> = entry.ts.map(|at| format_local_time(at).into());
        let Some(wake) = control_wake(message) else {
            let told = tcode_core::notice::terminal_notice(message);
            let open = told.and_then(|told| self.terminal_link(told.terminal, None, cx));
            let (sentence, detail) = match told {
                Some(told) => (
                    tools::terminal::ending_sentence(told.ending),
                    Some(tools::terminal::told_detail(&told)),
                ),
                None => (one_line(message), None),
            };
            return notices::activity_line(
                Activity {
                    key,
                    icon: IconName::Bell,
                    tone: None,
                    actor: None,
                    sentence,
                    detail,
                    at,
                    open,
                    received,
                },
                &self.motion,
            );
        };
        let named = self.named_thread(wake.thread_id, wake.machine, Some(&wake.title), cx);
        if let Some(event @ (WatchEvent::NeedsApproval | WatchEvent::NeedsInput)) = wake.event {
            return self.compose_watched_request(
                (turn, entry, key),
                &wake,
                event,
                named,
                (delivery, received),
                window,
                cx,
            );
        }
        let icon = match wake.event {
            Some(WatchEvent::TurnCompleted) => IconName::CircleCheck,
            Some(WatchEvent::Idle) => IconName::Hourglass,
            Some(WatchEvent::Settled) => IconName::Check,
            Some(WatchEvent::PrChanged) => IconName::GitPullRequest,
            _ => IconName::Bell,
        };
        let detail = match wake.event {
            Some(WatchEvent::PrChanged) => wake.detail.map(pull_request_states),
            _ => None,
        };
        let open = named.on_open.clone().map(|on_open| {
            Box::new(
                move |event: &Activation, window: &mut Surface, cx: &mut ClientUi| {
                    on_open(event, window, cx)
                },
            ) as components::changed_files::ClickHandler
        });
        notices::activity_line(
            Activity {
                key,
                icon,
                tone: None,
                actor: Some(Actor {
                    title: named.title,
                    machine: named.machine,
                    on_open: named.on_open.map(|on_open| {
                        Box::new(
                            move |event: &Activation, window: &mut Surface, cx: &mut ClientUi| {
                                on_open(event, window, cx)
                            },
                        ) as components::changed_files::ClickHandler
                    }),
                }),
                sentence: wake.sentence(ACTOR),
                detail,
                at,
                open,
                received,
            },
            &self.motion,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn compose_watched_request(
        &self,
        (turn, entry, key): (usize, &TimelineEntry, String),
        wake: &ControlWake<'_>,
        event: WatchEvent,
        named: Named,
        (delivery, received): (SmolStr, Option<event_card::Received>),
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let approval = event == WatchEvent::NeedsApproval;
        let waiting = match wake.machine {
            None => {
                let store = self.workspace_store.read(cx);
                if approval {
                    store.pending_approval_for(wake.thread_id)
                } else {
                    store.pending_user_input_for(wake.thread_id)
                }
            }
            Some(_) => false,
        };
        let chip = waiting.then(|| {
            (
                StatusTone::Warning,
                SmolStr::from(if approval {
                    tr_s!("chat.callback_card.approval")
                } else {
                    tr_s!("chat.callback_card.question")
                }),
            )
        });
        let body = wake.request_detail().map(|detail| {
            if approval {
                Body::Inline {
                    state: self.keyed_markdown(format!("{key}-body"), &detail, window, cx),
                    image_host: self.workspace_store.read(cx).image_host(),
                    text: detail,
                }
            } else {
                Body::Text(detail)
            }
        });
        let tile = match named.glyph {
            Some(glyph) => Tile::Glyph(Box::new(glyph)),
            None => Tile::Icon(IconName::MessageSquare),
        };
        let kind = if approval {
            tr_s!("chat.message_kind.asks_approval")
        } else {
            tr_s!("chat.message_kind.asks")
        };
        message_card(MessageCard {
            sender: Sender {
                tile,
                title: named.title,
                machine: named.machine,
                on_open: named.on_open,
            },
            kind: kind.into(),
            delivery: Some(delivery),
            at: entry.ts.map(|at| format_local_time(at).into()),
            chip,
            body,
            attachments: None,
            fold: None,
            received,
            request: None,
            expanded: self.expanded.contains(&key),
            on_expand: toggle(turn, key.clone(), cx),
            overflow: self.overflow(turn, &key, cx),
            motion: self.motion.clone(),
            key,
        })
    }
}

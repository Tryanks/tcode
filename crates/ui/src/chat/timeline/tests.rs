use super::*;
use crate::chat::tests::*;
use crate::test_frames::TestPage;
use crate::test_frames::{click, draw, draw_settled};
use agent::ItemStatus;
use std::sync::atomic::Ordering;
use tcode_core::session::TurnMeta;

#[test]
fn a_paused_reader_on_the_live_window_stays_put_as_it_folds() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::scene::ListPosition;
    use crate::test_frames::Driver;
    use fuju::Modifiers;
    use tcode_core::session::SteeringStatus;

    let tool = |id: &str| {
        entry(
            id,
            EntryContent::Item(ItemContent::ToolCall {
                image_reads: Vec::new(),
                name: "read".into(),
                input: serde_json::json!({ "path": id }),
                output: None,
                status: ItemStatus::Completed,
                family: None,
                workflow: None,
            }),
        )
    };
    let mut timeline = Timeline::default();
    timeline.turns = vec![TurnMeta {
        running: true,
        ..TurnMeta::default()
    }];
    timeline.entries.push(entry("user", user_item("go")));
    for index in 0..20 {
        timeline.entries.push(tool(&format!("tool-{index}")));
    }
    for index in 0..12 {
        timeline.entries.push(entry(
            &format!("steer-{index}"),
            EntryContent::Steer {
                text: format!("queued steer {index}"),
                status: SteeringStatus::Pending,
                attachments: Vec::new(),
            },
        ));
    }

    let mut thread = ScriptedThread::new(cx, log_of(&timeline), 0, true);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, cx) = thread.open(cx);
    let cx: &mut Driver = cx;
    thread.deliver(cx);
    draw_settled(cx);
    view.update(cx, |chat, cx| {
        chat.list_state.restore(ListPosition::default());
        cx.changed();
    });
    draw_settled(cx);
    let header = cx
        .bounds("worklog-header-0-tool-0")
        .expect("collapsed work log");
    cx.click_at(header.center(), Modifiers::default());
    draw_settled(cx);
    view.read_with(cx, |chat, _| chat.timeline())
        .update(cx, |chat, cx| {
            let live = chat
                .rows
                .iter()
                .position(|row| row.part == RowPart::WorkLogLive)
                .expect("an expanded live work log");
            chat.list_state.restore(ListPosition {
                index: live,
                offset: 70.,
            });
            cx.changed();
        });
    draw_settled(cx);
    let reading = cx
        .bounds("activity-row-tool-18")
        .expect("the activity under the reader")
        .top();
    let top = |cx: &mut Driver| cx.bounds("activity-row-tool-18").map(|bounds| bounds.top());

    let update = |thread: &mut ScriptedThread, events, cx: &mut Driver| {
        thread.send_window(events);
        thread.deliver(cx);
        draw_settled(cx);
        draw_settled(cx);
    };
    let completed = |id: &str| match &tool(id).content {
        EntryContent::Item(content) => agent::AgentEvent::ItemCompleted(agent::ThreadItem {
            id: id.into(),
            parent_item_id: None,
            content: content.clone(),
        }),
        _ => unreachable!("a tool is an item"),
    };
    update(
        &mut thread,
        vec![completed("tool-20"), completed("tool-21")],
        cx,
    );
    assert_eq!(
        top(cx),
        Some(reading),
        "new activities folding the live window moved the reader"
    );

    thread.set_running(false);
    update(
        &mut thread,
        vec![agent::AgentEvent::TurnCompleted {
            turn_id: "turn-0".into(),
            status: agent::TurnStatus::Completed,
            usage: None,
        }],
        cx,
    );
    assert_eq!(
        top(cx),
        Some(reading),
        "the live window settling moved the reader"
    );
}

#[test]
fn an_anchor_link_opens_its_thread_at_the_anchored_turn() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::test_frames::Driver;

    const TURNS: u64 = 12;
    const DELTAS: u64 = 40;
    let events = {
        let mut events = Vec::new();
        for turn in 0..TURNS {
            let answer = format!("answer-{turn}");
            events.push(agent::AgentEvent::TurnStarted {
                turn_id: turn.to_string(),
            });
            events.push(agent::AgentEvent::ItemCompleted(agent::ThreadItem {
                id: format!("user-{turn}"),
                parent_item_id: None,
                content: ItemContent::UserMessage {
                    text: format!("Question {turn}"),
                    attachments: Vec::new(),
                },
            }));
            events.push(agent::AgentEvent::ItemStarted(agent::ThreadItem {
                id: answer.clone(),
                parent_item_id: None,
                content: ItemContent::AssistantMessage {
                    text: String::new(),
                    summarized: false,
                },
            }));
            events.extend((0..DELTAS).map(|_| agent::AgentEvent::Delta {
                item_id: answer.clone(),
                kind: agent::DeltaKind::AssistantText,
                text: "word ".into(),
            }));
            events.push(agent::AgentEvent::ItemCompleted(agent::ThreadItem {
                id: answer,
                parent_item_id: None,
                content: ItemContent::AssistantMessage {
                    text: "word ".repeat(DELTAS as usize),
                    summarized: false,
                },
            }));
            events.push(agent::AgentEvent::TurnCompleted {
                turn_id: turn.to_string(),
                status: agent::TurnStatus::Completed,
                usage: None,
            });
        }
        events
    };
    let rows = events.len() as u64;
    let (mut live, session_id) = seeded_store(cx, events, false, None, Default::default());
    cx.update(|cx| cx.set_reduce_motion(true));
    let store = live.store.clone();
    let link = live.driver.link.clone();
    let page = live.driver.await_with_events(
        cx,
        link.query(tcode_protocol::Query::SessionHistoryPage {
            session_id: session_id.clone(),
            before: u64::MAX,
            limit: 1,
        }),
    );
    assert!(
        matches!(
            page,
            Ok(tcode_protocol::QueryResponse::SessionHistoryPage { end, .. }) if end == rows
        ),
        "the recorded events are the log's only rows: {page:?}"
    );
    let window_state = cx.model(|_| WindowState::default());
    let (chat, cx) = crate::chat::tests::add_chat_window(cx, |window, cx| {
        ChatView::new(
            store.clone(),
            window_state,
            Some(session_id.clone()),
            window,
            cx,
        )
    });
    let cx: &mut Driver = cx;
    cx.resize(fuju::Size::new((1_024.), 700.));
    chat.update(cx, |chat, cx| {
        chat.set_session(Some(session_id.clone()), cx)
    });

    let opened = |cx: &mut Driver| {
        let view = chat.clone();
        let (row, highlighted, first) =
            view.read_with(cx, |chat, _| chat.timeline())
                .read_with(cx, |chat, cx| {
                    let row = chat.list_state.top().index;
                    (
                        chat.rows.get(row).map(|row| row.turn),
                        chat.highlighted_turn,
                        chat.workspace_store
                            .read(cx)
                            .absolute_turn_for(chat.session_id.as_deref(), 0),
                    )
                });
        let turn = row.filter(|turn| highlighted == Some(first + *turn))?;
        store
            .read_with(cx, |store, cx| {
                store.with_timeline_for(
                    store.sole_thread().as_deref(),
                    |timeline| {
                        timeline
                            .entries
                            .iter()
                            .find(|entry| {
                                entry.turn == turn
                                    && matches!(
                                        entry.content,
                                        EntryContent::Item(ItemContent::UserMessage { .. })
                                    )
                            })
                            .map(|entry| entry.id.clone())
                    },
                    cx,
                )
            })
            .flatten()
    };
    for turn in [1, 9] {
        let expected = format!("user-{turn}");
        store.update(cx, |store, cx| {
            let position = turn * (DELTAS + 5) + 1;
            store.show_thread_at_position(session_id.clone(), position, cx);
        });
        live.driver.settle_until(cx, &expected, |cx| {
            opened(cx).as_deref() == Some(expected.as_str())
        });
    }
    live.shutdown(cx);
}

#[test]
fn a_streaming_reply_is_followed_until_the_reader_scrolls_up() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::test_frames::Driver;

    let user = |turn: usize| {
        agent::AgentEvent::ItemCompleted(agent::ThreadItem {
            id: format!("user-{turn}"),
            parent_item_id: None,
            content: ItemContent::UserMessage {
                text: format!("Question {turn}"),
                attachments: Vec::new(),
            },
        })
    };
    let mut events = Vec::new();
    for turn in 0..4 {
        events.extend([
            agent::AgentEvent::TurnStarted {
                turn_id: turn.to_string(),
            },
            user(turn),
            agent::AgentEvent::ItemCompleted(agent::ThreadItem {
                id: format!("answer-{turn}"),
                parent_item_id: None,
                content: ItemContent::AssistantMessage {
                    text: "An earlier answer.\n\n".repeat(8),
                    summarized: false,
                },
            }),
            agent::AgentEvent::TurnCompleted {
                turn_id: turn.to_string(),
                status: agent::TurnStatus::Completed,
                usage: None,
            },
        ]);
    }
    events.extend([
        agent::AgentEvent::TurnStarted {
            turn_id: "4".into(),
        },
        user(4),
        agent::AgentEvent::ItemStarted(agent::ThreadItem {
            id: "streaming".into(),
            parent_item_id: None,
            content: ItemContent::AssistantMessage {
                text: String::new(),
                summarized: false,
            },
        }),
    ]);
    let mut thread = ScriptedThread::new(cx, events, 0, true);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, cx) = thread.open(cx);
    let cx: &mut Driver = cx;
    thread.deliver(cx);
    draw_settled(cx);
    let list = view.read_with(cx, |chat, _| chat.list_state.clone());
    assert!(list.following());
    assert!(list.limit() > list.viewport().height, "the thread scrolls");

    let store = thread.store.clone();
    let streamed = |cx: &TestPage| {
        store.read_with(cx, |store, cx| {
            store
                .with_timeline_for(
                    store.sole_thread().as_deref(),
                    |timeline| {
                        timeline
                            .entries
                            .last()
                            .and_then(|entry| match &entry.content {
                                EntryContent::Item(ItemContent::AssistantMessage {
                                    text, ..
                                }) => Some(text.len()),
                                _ => None,
                            })
                    },
                    cx,
                )
                .flatten()
                .unwrap_or(0)
        })
    };
    let mut stream = |delta: usize, cx: &mut Driver| {
        let before = streamed(cx);
        thread.stream(vec![agent::AgentEvent::Delta {
            item_id: "streaming".into(),
            kind: agent::DeltaKind::AssistantText,
            text: format!("Paragraph {delta} of the streamed answer.\n\n"),
        }]);
        thread.deliver(cx);
        assert_ne!(streamed(cx), before, "the delta arrived");
        draw_settled(cx);
    };
    for delta in 0..12 {
        stream(delta, cx);
        assert!(list.following(), "delta {delta} paused following");
    }

    let scroll = |delta: f32, phase: fuju::Touch, cx: &mut Driver| {
        cx.event(crate::scene::Wheel {
            position: list.viewport().center(),
            delta: gpui::ScrollDelta::Pixels(fuju::Point::new(0., delta)),
            touch_phase: phase,
            ..Default::default()
        });
        draw_settled(cx);
    };
    scroll(0., fuju::Touch::Start, cx);
    for delta in 12..18 {
        stream(delta, cx);
        scroll(0.5, fuju::Touch::Move, cx);
    }
    scroll(0., fuju::Touch::End, cx);
    let read = -list.offset();
    assert!(
        !list.following(),
        "six packets of half a pixel left the reader following"
    );
    for delta in 18..24 {
        stream(delta, cx);
        assert!(!list.following(), "delta {delta} resumed following");
        assert_eq!(-list.offset(), read, "delta {delta} moved the reader");
    }
    scroll(-100_000., fuju::Touch::Move, cx);
    stream(24, cx);
    assert!(list.following());
}

#[test]
fn scroll_pill_over_inline_image_does_not_open_lightbox() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::scene::{PointerButton, Wheel};
    use fuju::{Modifiers, Touch};
    use gpui::ScrollDelta;

    let path = std::env::temp_dir().join(format!(
        "tcode-pill-image-{}-{}.png",
        std::process::id(),
        NEXT_RESIDENCY_TEST_ID.fetch_add(1, Ordering::Relaxed)
    ));
    image::RgbaImage::from_pixel(400, 1000, image::Rgba([40, 80, 120, 255]))
        .save(&path)
        .unwrap();
    let mut timeline = synthetic_markdown_timeline(1);
    Arc::make_mut(timeline.entries.last_mut().unwrap()).content = assistant(&format!(
        "![shot]({})\n\n{}",
        path.display(),
        "Text after the screenshot.\n\n".repeat(80)
    ));
    let (store, window_state, session_id, mut live, _) =
        seed_chat_scripted(cx, log_of(&timeline), false, None, false);
    cx.update(|cx| cx.set_reduce_motion(true));
    struct LoadedImageChat {
        chat: Model<ChatView>,
        sources: Vec<crate::scene::PictureSource>,
        ready: std::rc::Rc<std::cell::Cell<bool>>,
    }
    impl crate::scene::Component for LoadedImageChat {
        fn view(
            &mut self,
            window: &mut crate::session::Surface,
            cx: &mut crate::session::ModelCx<Self>,
        ) -> impl crate::scene::IntoWidget {
            let mut loaded = true;
            for source in &self.sources {
                match source.resolve(window, cx) {
                    Some(Ok(_)) => {}
                    Some(Err(error)) => panic!("inline host image load failed: {error:?}"),
                    None => loaded = false,
                }
            }
            self.ready.set(loaded);
            self.chat.read(cx).frame()
        }
    }
    let ready = std::rc::Rc::new(std::cell::Cell::new(false));
    let image_sources = vec![crate::store::image_preview(
        store.read_with(cx, |store, _| store.image_host()),
        path.clone(),
        crate::store::MAX_PREVIEW_PIXELS as f32,
        false,
    )];
    let (root, cx) = cx.mount(|window, cx| {
        let chat = cx.model(|cx| {
            ChatView::new(
                store.clone(),
                window_state,
                Some(session_id.clone()),
                window,
                cx,
            )
        });
        let surface = cx.model(|_| LoadedImageChat {
            chat,
            sources: image_sources,
            ready: ready.clone(),
        });
        crate::overlay::Root::new(surface, window, cx)
    });
    let view = root.read_with(cx, |root, cx| {
        root.view()
            .clone()
            .downcast::<LoadedImageChat>()
            .unwrap()
            .read(cx)
            .chat
            .clone()
    });
    cx.resize(fuju::Size::new(393., 600.));
    live.driver
        .settle_until(cx, "the inline host image to load", |_| ready.get());
    let list = view.read_with(cx, |chat, _| chat.list_state.clone());
    let row = cx.bounds("timeline-row-2").unwrap_or_else(|| {
        panic!(
            "last assistant row: selected={:?}, list_items={}",
            store.read_with(cx, |store, _| store.sole_thread()),
            list.len()
        )
    });
    cx.event(Wheel {
        position: list.viewport().center(),
        delta: ScrollDelta::Pixels(fuju::Point::new(0., list.viewport().y - row.top())),
        touch_phase: Touch::Move,
        ..Default::default()
    });
    draw_settled(cx);
    let pill = cx.bounds("scroll-to-end").expect("pill above the image");
    let click = |position, cx: &mut crate::test_frames::Driver| {
        cx.move_to(position, Modifiers::default());
        cx.press(position, PointerButton::Primary, Modifiers::default());
        cx.release(position, PointerButton::Primary, Modifiers::default());
        draw_settled(cx);
    };
    click(fuju::Point::new(pill.center().x, pill.top() - 40.), cx);
    live.driver
        .settle_until(cx, "the exposed image's explicit read", |cx| {
            cx.bounds("image-viewer-image").is_some()
        });
    cx.keys("escape");
    draw_settled(cx);
    assert!(cx.bounds("image-viewer-image").is_none());
    assert!(!list.following());

    let pill = cx.bounds("scroll-to-end").unwrap();
    click(pill.center(), cx);
    assert!(list.following(), "pill click must reach the tail");
    assert!(
        cx.bounds("image-viewer-image").is_none(),
        "pill click opened the image underneath"
    );
    live.shutdown(cx);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_message_sent_from_behind_the_end_brings_the_conversation_there() {
    let cx = &mut crate::test_frames::TestPage::new();
    use fuju::Modifiers;
    use tcode_protocol::{ClientPayload, Command};

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Outcome {
        Delivered,
        SettingOff,
        Refused,
    }
    for case in [Outcome::Delivered, Outcome::SettingOff, Outcome::Refused] {
        let (host, session_id) = seeded_chat_host_on(
            cx,
            log_of(&synthetic_markdown_timeline(15)),
            false,
            Some(agent::ProviderKind::ClaudeCode),
            tcode_runtime::app::scripted_provider(agent::ProviderKind::ClaudeCode).launcher,
        );
        cx.update(|cx| cx.set_reduce_motion(true));
        let sender: tcode_client::outgoing::Outgoing = if case == Outcome::Refused {
            let (to_proxy, proxy) = async_channel::unbounded::<String>();
            let to_host = host.to_host.clone();
            std::thread::spawn(move || {
                while let Ok(line) = proxy.recv_blocking() {
                    let mut message = tcode_protocol::decode_client_line(&line).unwrap();
                    if let ClientPayload::Command(Command::SendTurn { session_id, .. }) =
                        &mut message.payload
                    {
                        *session_id = "gone".into();
                    }
                    let line = tcode_protocol::encode_line(&message).unwrap();
                    if to_host.send_blocking(line).is_err() {
                        break;
                    }
                }
                to_host.close();
            });
            to_proxy.into()
        } else {
            host.to_host.clone().into()
        };
        let mut driver = crate::store::tests::LocalHostDriver::from_link(
            tcode_client::HostLink::new(sender, host.from_host.clone()),
        );
        let store = cx.model(|cx| {
            WorkspaceStore::new_attached(
                driver.link.clone(),
                crate::store::WorkspaceAttachment::Local,
                None,
                None,
                cx,
            )
        });
        driver.wait_until(cx, "workspace baseline", |cx| {
            store.read_with(cx, |store, _| store.baseline_ready())
        });
        if case == Outcome::SettingOff {
            store.update(cx, |store, _| {
                store.patch_settings(tcode_protocol::SettingsPatch::ScrollToLatestOnSend(false))
            });
            driver.wait_until(cx, "the setting off", |cx| {
                store.read_with(cx, |store, _| !store.settings().scroll_to_latest_on_send)
            });
        }
        store.update(cx, |store, cx| store.show_alone(session_id.clone(), cx));
        driver.wait_until(cx, "the conversation", |cx| {
            store.read_with(cx, |store, cx| {
                !store.chat_loading_for(store.sole_thread().as_deref(), cx)
            })
        });
        let window_state = cx.model(|_| WindowState::default());
        let (view, cx) = crate::chat::tests::add_chat_window(cx, |window, cx| {
            ChatView::new(
                store.clone(),
                window_state,
                Some(session_id.clone()),
                window,
                cx,
            )
        });
        cx.resize(fuju::Size::new(800., 700.));
        draw_settled(cx);
        let list = view.read_with(cx, |chat, _| chat.list_state.clone());
        let height = list.viewport().height;
        let center = list.viewport().center();
        cx.move_to(center, Modifiers::default());
        for (phase, delta) in [(fuju::Touch::Start, 0.), (fuju::Touch::Move, height * 1.5)] {
            cx.event(crate::scene::Wheel {
                position: center,
                delta: gpui::ScrollDelta::Pixels(fuju::Point::new(0., delta)),
                touch_phase: phase,
                ..Default::default()
            });
        }
        draw_settled(cx);
        assert!(!list.following());
        let offset = || list.offset();
        let away = offset();

        view.update_in(cx, |chat, window, cx| chat.focus_composer(window, cx));
        cx.type_text("Where were we?");
        draw(cx);
        let send = cx.bounds("send-message").expect("send button");
        cx.click_at(send.center(), Modifiers::default());
        assert!(driver.link.pending_commands().iter().any(|(_, command)| {
            matches!(command, Command::SendTurn { session_id: target, .. } if target == &session_id)
        }), "the click sent the message for {case:?}");
        driver.wait_until(cx, "the send's outcome", |cx| {
            store.read_with(cx, |store, cx| {
                let deliveries = store.delivery_messages_for(Some(&session_id), cx);
                match case {
                    Outcome::Refused => deliveries.iter().any(|(.., failure, _)| failure.is_some()),
                    _ => deliveries.is_empty(),
                }
            })
        });
        draw_settled(cx);
        if case == Outcome::Delivered {
            assert!(list.following(), "the send left the reader behind");
        } else {
            assert!(!list.following(), "{case:?} moved the reader");
            assert!(
                (offset() - away).abs() <= 1.,
                "{case:?} moved the reader: {away:?} -> {:?}",
                offset()
            );
        }
        driver.shutdown(cx, &host);
    }
}

#[test]
fn jump_to_latest_shows_behind_the_end_and_the_reader_keeps_their_place() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::scene::{Component, IntoWidget};
    use crate::session::{ModelCx, Surface};
    use crate::test_frames::Driver;

    struct TouchChat(Model<ChatView>);
    impl Component for TouchChat {
        fn view(&mut self, _: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
            self.0.read(cx).frame()
        }
    }
    const RECORDS: usize = 5;
    let log = |turns: usize| log_of(&synthetic_markdown_timeline(turns));
    let mut thread = ScriptedThread::new(cx, log(50), 25 * RECORDS, false);
    cx.update(|cx| cx.set_reduce_motion(true));
    let store = thread.store.clone();
    let window_state = cx.model(|_| WindowState::default());
    let (root, cx) = cx.mount(|window, cx| {
        TouchChat(
            cx.model(|cx| ChatView::new(store, window_state, Some(THREAD.to_owned()), window, cx)),
        )
    });
    thread.deliver(cx);
    let view = root.read_with(cx, |root, _| root.0.clone());
    cx.resize(fuju::Size::new(393., 852.));
    draw_settled(cx);
    let list = view.read_with(cx, |chat, _| chat.list_state.clone());
    let height = list.viewport().height;
    assert!(height > 0.);
    assert!(cx.bounds("scroll-to-end").is_none());
    let scroll = |distance, phase, cx: &mut Driver| {
        cx.event(crate::scene::Wheel {
            position: list.viewport().center(),
            delta: gpui::ScrollDelta::Pixels(fuju::Point::new(0., distance)),
            touch_phase: phase,
            ..Default::default()
        });
        draw_settled(cx);
    };
    scroll(height * 3., fuju::Touch::Move, cx);
    assert!(
        cx.bounds("scroll-to-end").is_some(),
        "jump to latest must appear three screens above the tail (position {:?}, end {:?})",
        list.top(),
        list.at_end()
    );
    assert!(!list.following());
    scroll(list.top().offset - 7., fuju::Touch::Move, cx);
    let before = list.top();
    assert!(before.index > 0);
    assert_eq!(before.offset, 7.);
    assert!(
        thread.answer_page(20 * RECORDS).is_some(),
        "a page was asked for"
    );
    thread.deliver(cx);
    draw_settled(cx);
    assert!(cx.bounds("scroll-to-end").is_some(), "prepend hides jump");
    assert_eq!(list.top().index, before.index + 60);
    assert_eq!(list.top().offset, before.offset);

    let button = cx.bounds("scroll-to-end").unwrap();
    cx.click_at(button.center(), fuju::Modifiers::default());
    draw_settled(cx);
    assert!(cx.bounds("scroll-to-end").is_none());
    assert!(list.following());
    thread.stream(log(51).split_off(50 * RECORDS));
    thread.deliver(cx);
    draw_settled(cx);
    assert!(cx.bounds("scroll-to-end").is_none());
    assert!(list.following());

    scroll(height * 3., fuju::Touch::Start, cx);
    assert!(
        cx.bounds("scroll-to-end").is_some(),
        "a touch pan hides jump"
    );
    assert!(!list.following());
    let before = list.top();
    thread.stream(log(52).split_off(51 * RECORDS));
    thread.deliver(cx);
    draw_settled(cx);
    assert!(cx.bounds("scroll-to-end").is_some());
    assert_eq!(
        list.top().index,
        before.index,
        "new turn steals reading position"
    );
    assert_eq!(list.top().offset, before.offset);
    assert!(!list.following());
}

#[test]
fn a_scrolling_capture_starts_where_the_reader_is_stops_at_the_ends_and_restores_them() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::scene::ListPosition;
    let (store, window_state, session_id) = seed_chat(cx, synthetic_markdown_timeline(20));
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, cx) = crate::chat::tests::add_chat_window(cx, |window, cx| {
        ChatView::new(store, window_state, Some(session_id), window, cx)
    });
    cx.resize(fuju::Size::new(393., 852.));
    let draw =
        |cx: &mut crate::test_frames::Driver| cx.update(|window, cx| window.draw(cx).clear(cx));
    crate::test_frames::draw_settled(cx);
    let list = view.read_with(cx, |chat, _| chat.list_state.clone());
    assert!(list.following());
    let settle = |offset: f32, cx: &mut crate::test_frames::Driver| {
        for _ in 0..8 {
            let scroll = view
                .read_with(cx, |chat, _| chat.timeline())
                .update(cx, |chat, cx| chat.capture_scroll(offset, cx))
                .expect("a capture is in progress");
            if !scroll.moved {
                return scroll.reached;
            }
            draw(cx);
        }
        panic!("the timeline kept moving");
    };

    assert!(
        view.read_with(cx, |chat, _| chat.timeline())
            .update(cx, |chat, cx| chat.capture_begin(cx))
    );
    let viewport = view
        .read_with(cx, |chat, _| chat.timeline())
        .read_with(cx, |chat, _| chat.capture_viewport());
    assert!(viewport.is_some());
    assert!(!list.following(), "layout must not snap back to the end");
    assert_eq!(settle(0., cx), 0., "the first tile is the screen itself");
    assert_eq!(settle(-400., cx), -400.);
    assert_eq!(
        settle(400., cx),
        0.,
        "nothing lies below the end of the content"
    );
    settle(-1.0e6, cx);
    assert_eq!(
        list.top().index,
        0,
        "the tile above the first turn stops at the top"
    );
    view.read_with(cx, |chat, _| chat.timeline())
        .update(cx, |chat, cx| chat.capture_end(cx));
    assert!(list.following());
    assert_eq!(
        view.read_with(cx, |chat, _| chat.timeline())
            .update(cx, |chat, cx| chat.capture_scroll(0., cx)),
        None,
        "tiles after the end are refused"
    );

    list.follow(false);
    let anchor = ListPosition {
        index: 10,
        offset: 7.,
    };
    list.restore(anchor);
    view.update(cx, |_, cx| cx.changed());
    draw(cx);
    assert!(
        view.read_with(cx, |chat, _| chat.timeline())
            .update(cx, |chat, cx| chat.capture_begin(cx))
    );
    assert_eq!(settle(0., cx), 0.);
    assert_eq!(settle(300., cx), 300.);
    assert!(list.top().index >= 10);
    view.read_with(cx, |chat, _| chat.timeline())
        .update(cx, |chat, cx| chat.capture_end(cx));
    let restored = list.top();
    assert_eq!(restored.index, anchor.index);
    assert_eq!(restored.offset, anchor.offset);
    assert!(!list.following());
}

#[test]
fn completing_the_only_partial_turn_keeps_the_reading_anchor() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::scene::ListPosition;
    let mut full = synthetic_markdown_timeline(2);
    let long_answer = "A paragraph of the answer.\n\n".repeat(80);
    full.entries.pop();
    full.entries
        .push(at_turn(entry("assistant-1", assistant(&long_answer)), 1));
    let mut thread = ScriptedThread::new(cx, log_of(&full), 8, false);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, cx) = thread.open(cx);
    thread.deliver(cx);
    for _ in 0..2 {
        view.update(cx, |_, cx| cx.changed());
        draw_settled(cx);
    }
    let (list, placeholder, leading) =
        view.read_with(cx, |chat, _| chat.timeline())
            .read_with(cx, |chat, _| {
                (
                    chat.list_state.clone(),
                    chat.history_placeholder_height,
                    chat.leading_space(),
                )
            });
    assert!(placeholder > 0., "earlier history is still unloaded");
    list.follow(false);
    list.restore(ListPosition {
        index: 0,
        offset: leading + 20.,
    });
    view.update(cx, |_, cx| cx.changed());
    draw_settled(cx);
    assert!(
        thread.answer_page(8).is_some(),
        "the first page was asked for"
    );
    thread.deliver(cx);
    draw_settled(cx);
    let anchor = list.top();
    assert_eq!(
        (anchor.index, anchor.offset),
        (5, 20.),
        "the completed turn keeps its reader at the same content offset"
    );
    assert!(
        !list.following(),
        "the page must not reset the list to its tail"
    );
}

#[test]
fn a_page_that_moves_an_item_or_reuses_ids_keeps_the_reader_in_place() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::test_frames::Driver;

    const TURNS: usize = 12;
    let agent = |status| agent::ThreadItem {
        id: "agent-0".into(),
        parent_item_id: None,
        content: agent::ItemContent::Subagent {
            agent_type: "general-purpose".into(),
            description: "Survey the code".into(),
            status,
            summary: None,
            model: None,
            effort: None,
            in_run: None,
        },
    };
    for reused_item in [false, true] {
        let events: Vec<_> = (0..TURNS)
            .flat_map(|turn| {
                let mut events = vec![
                    agent::AgentEvent::TurnStarted {
                        turn_id: turn.to_string(),
                    },
                    user_event(&format!("user-{turn}"), &format!("Question {turn}")),
                ];
                if turn == 2 || turn == 8 {
                    if reused_item {
                        let item = agent::ThreadItem {
                            id: "reused-call".into(),
                            parent_item_id: None,
                            content: agent::ItemContent::ToolCall {
                                image_reads: Vec::new(),
                                name: "read".into(),
                                input: serde_json::json!({ "path": format!("turn-{turn}.rs") }),
                                output: Some("ok".into()),
                                status: ItemStatus::Completed,
                                family: None,
                                workflow: None,
                            },
                        };
                        events.push(agent::AgentEvent::ItemStarted(item.clone()));
                        events.push(agent::AgentEvent::ItemCompleted(item));
                    } else if turn == 2 {
                        events.push(agent::AgentEvent::ItemStarted(agent(
                            agent::ItemStatus::InProgress,
                        )));
                    } else {
                        events.push(agent::AgentEvent::ItemCompleted(agent(
                            agent::ItemStatus::Completed,
                        )));
                    }
                }
                events.extend([
                    answer_event(
                        &format!("answer-{turn}"),
                        &format!("Answer {turn}, one paragraph of several.\n\n").repeat(8),
                    ),
                    agent::AgentEvent::TurnCompleted {
                        turn_id: turn.to_string(),
                        status: agent::TurnStatus::Completed,
                        usage: None,
                    },
                ]);
                events
            })
            .collect();
        let held_from = events
            .iter()
            .position(
                |event| matches!(event, agent::AgentEvent::TurnStarted { turn_id } if turn_id == "6"),
            )
            .unwrap();
        let mut thread = ScriptedThread::new(cx, events, held_from, false);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (view, cx) = thread.open(cx);
        draw_settled(cx);
        let list = view.read_with(cx, |chat, _| chat.list_state.clone());
        assert!(list.following());
        for (phase, delta) in [
            (fuju::Touch::Start, 0.),
            (fuju::Touch::Move, 700.),
            (fuju::Touch::End, 0.),
        ] {
            cx.event(crate::scene::Wheel {
                position: list.viewport().center(),
                delta: gpui::ScrollDelta::Pixels(fuju::Point::new(0., delta)),
                touch_phase: phase,
                ..Default::default()
            });
        }
        draw_settled(cx);
        assert!(!list.following());
        let on_screen = |cx: &mut Driver| {
            (6..TURNS)
                .filter_map(|turn| {
                    let bounds = cx.bounds(format!("user-bubble-user-{turn}").leak())?;
                    bounds
                        .intersects(&list.viewport())
                        .then_some((turn, bounds.top()))
                })
                .collect::<Vec<_>>()
        };
        let reading = on_screen(cx);
        assert!(!reading.is_empty(), "a question is on screen");
        let rows = list.len();

        assert!(thread.answer_page(held_from).is_some());
        cx.flush();
        draw_settled(cx);
        assert!(list.len() > rows, "the page landed");
        assert!(
            !list.following(),
            "the page sent the reader back to the end"
        );
        let assert_same_position = |cx: &mut Driver, context: &str| {
            let now = on_screen(cx);
            for (turn, top) in &reading {
                let moved = now
                    .iter()
                    .find(|(seen, _)| seen == turn)
                    .map(|(_, now)| *now);
                assert!(
                    moved.is_some_and(|now| (now - *top).abs() < 1.),
                    "{context}: question {turn} moved from {top:?} to {moved:?}"
                );
            }
        };
        assert_same_position(cx, "after history page");
        if reused_item {
            thread.store.update(cx, |_, cx| cx.changed());
            draw_settled(cx);
            assert!(
                !list.following(),
                "an unrelated store notification reset the reader to the tail"
            );
            assert_same_position(cx, "after unrelated store notify");
        }
    }
}

#[test]
fn a_page_of_history_leaves_what_the_reader_opened_with_its_turn() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::scene::PointerButton;
    use crate::test_frames::Driver;
    use fuju::Modifiers;

    let command = |id: String| {
        agent::AgentEvent::ItemCompleted(agent::ThreadItem {
            id: id.clone(),
            parent_item_id: None,
            content: agent::ItemContent::CommandExecution {
                command: format!("cargo test {id}"),
                input: Vec::new(),
                output: "ok\n".into(),
                exit_code: Some(0),
                status: ItemStatus::Completed,
            },
        })
    };
    let changed = |turn: usize| {
        let files = if turn == 3 { 4 } else { 1 };
        (0..files)
            .map(|file| {
                let path = format!("t{turn}_f{file}.rs");
                format!(
                    "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n\
                         @@ -1 +1 @@\n-fn old() {{}}\n+fn new() {{}}\n"
                )
            })
            .collect::<String>()
    };
    let turn = |turn: usize| {
        [
            agent::AgentEvent::TurnStarted {
                turn_id: turn.to_string(),
            },
            user_event(&format!("user-{turn}"), &format!("Question {turn}")),
            command(format!("cmd-{turn}-a")),
            command(format!("cmd-{turn}-b")),
            answer_event(
                &format!("answer-{turn}"),
                &format!("Answer {turn} reads the whole build and every test it runs."),
            ),
            agent::AgentEvent::TurnChangesUpdated {
                turn_id: turn.to_string(),
                changes: agent::file_changes_from_unified_diff(&changed(turn)).changes,
                completeness: agent::ChangeCompleteness::Exact,
            },
            agent::AgentEvent::TurnCompleted {
                turn_id: turn.to_string(),
                status: agent::TurnStatus::Completed,
                usage: None,
            },
        ]
    };
    let events: Vec<_> = (0..4).flat_map(turn).collect();
    let mut thread = ScriptedThread::new(cx, events, 7, false);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, cx) = thread.open(cx);
    thread.deliver(cx);
    draw_settled(cx);
    click(cx, "worklog-header-2-cmd-3-a");
    let third = cx
        .bounds("changed-file-chip-file-t3_f2.rs")
        .expect("turn 3's third file");
    cx.click_at(
        fuju::Point::new(third.right() + 16., third.center().y),
        Modifiers::default(),
    );
    draw_settled(cx);
    let answer = cx
        .bounds("markdown-block-0")
        .expect("the last answer, the last message painted");
    let (start, end) = (
        fuju::Point::new(answer.left() + 2., answer.center().y),
        fuju::Point::new(answer.left() + 120., answer.center().y),
    );
    cx.press(start, PointerButton::Primary, Modifiers::default());
    draw_settled(cx);
    cx.move_to(end, Modifiers::default());
    draw_settled(cx);
    cx.release(end, PointerButton::Primary, Modifiers::default());
    draw_settled(cx);
    let timeline = view.read_with(cx, |chat, _| chat.timeline());
    let opened = |cx: &mut Driver| {
        let selected = timeline.read_with(cx, |timeline, cx| {
            timeline.selection.read(cx).selected_text(cx)
        });
        (
            cx.bounds("activity-row-cmd-3-a").is_some(),
            cx.bounds("changed-file-chip-file-t3_f3.rs").is_some(),
            selected,
        )
    };
    let before = opened(cx);
    assert!(before.0 && before.1, "turn 3's Work Log and its files open");
    assert!(
        before.2.starts_with("Answer 3"),
        "the drag selected turn 3's answer: {:?}",
        before.2
    );

    assert_eq!(
        thread.answer_page(7),
        Some(7),
        "the window asked for the page"
    );
    thread.deliver(cx);
    draw_settled(cx);
    assert_eq!(
        thread.store.read_with(cx, |store, cx| {
            store.with_timeline_for(Some(THREAD), |timeline| timeline.turns.len(), cx)
        }),
        Some(4),
        "the page landed"
    );
    assert_eq!(opened(cx), before, "what turn 3 had open went elsewhere");
}

#[test]
fn a_reader_at_the_top_stays_there_as_the_pages_fill_the_thread_in() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::scene::ListPosition;

    const TURNS: usize = 40;
    let mut thread = ScriptedThread::new(cx, qa_turns(TURNS, 8), 4 * (TURNS - 8), false);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, cx) = thread.open(cx);
    draw_settled(cx);
    let list = view.read_with(cx, |chat, _| chat.list_state.clone());
    let extent = list.limit();

    list.follow(false);
    list.restore(ListPosition {
        index: 0,
        offset: 0.,
    });
    view.update(cx, |_, cx| cx.changed());
    draw_settled(cx);
    let mut pages = 0;
    while thread.answer_page(16).is_some() {
        pages += 1;
        cx.flush();
        draw_settled(cx);
        assert_eq!(
            -list.offset(),
            0.,
            "page {pages} moved the reader off the top"
        );
    }
    assert_eq!(pages, (TURNS - 8) / 4, "the pages filled the thread in");
    let whole = list.limit();
    assert!(
        (whole - extent).abs() < whole * 0.05,
        "the thread spanned {extent:?} before it was held, {whole:?} after"
    );
}

#[test]
fn table_drag_in_a_long_reply_at_fractional_scale() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::scene::PointerButton;
    use fuju::Modifiers;

    let mut timeline = synthetic_markdown_timeline(25);
    Arc::make_mut(timeline.entries.last_mut().unwrap()).content = assistant(&format!(
        "{}| Priority | Plan | Details |\n| --- | --- | --- |\n\
        {}| P2 | GA | Database migration and compatibility |\n\n\
        Following paragraph.\n\nMore details.\n\nAnother paragraph.\n\nMore text.\n\n[Last link](https://example.com)",
        "Earlier text.\n\n".repeat(80),
        "| P1 | Review | Test the migration for compatibility with earlier releases and new clients |\n".repeat(25),
    ));
    let thread = ScriptedThread::new(cx, log_of(&timeline), 0, false);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, cx) = thread.open_at(fuju::Size::new(945.6, 800.), cx);
    cx.simulate_scale_factor_change(1.);
    thread.deliver(cx);
    draw_settled(cx);
    cx.simulate_scale_factor_change(1.25);
    draw_settled(cx);
    let selection = view.read_with(cx, |chat, cx| chat.timeline().read(cx).selection.clone());
    let cell = cx.bounds("markdown-table-cell-content-26-2").unwrap();
    let none = Modifiers::default();
    let start = fuju::Point::new(cell.left() + 1., cell.center().y);
    let end = fuju::Point::new(cell.right() - 1., start.y);
    let draw_without_refresh = |cx: &mut crate::test_frames::Driver| {
        cx.flush();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let drag = |cx: &mut crate::test_frames::Driver, from, to, after_scroll: bool| {
        if !after_scroll {
            cx.move_to(from, none);
            draw_without_refresh(cx);
        }
        cx.press(from, PointerButton::Primary, none);
        draw_without_refresh(cx);
        cx.move_to(to, none);
        draw_without_refresh(cx);
        cx.release(to, PointerButton::Primary, none);
        draw_without_refresh(cx);
        assert_eq!(
            selection.read_with(cx, |s, cx| s.selected_text(cx)),
            "Database migration and compatibility"
        );
    };
    drag(cx, start, end, false);
    drag(cx, end, start, false);
    for _ in 0..2 {
        cx.event(crate::scene::Wheel {
            position: cell.center(),
            delta: gpui::ScrollDelta::Pixels(fuju::Point::new(0., 78.4)),
            ..Default::default()
        });
        draw_without_refresh(cx);
        let moved = cx.bounds("markdown-table-cell-content-26-2").unwrap();
        assert!(moved.top() > cell.top());
        let delta = moved.origin - cell.origin;
        drag(cx, start + delta, end + delta, true);
    }
}

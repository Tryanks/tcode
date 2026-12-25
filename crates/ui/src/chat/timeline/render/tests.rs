use super::*;
use crate::chat::tests::*;
use crate::test_frames::{click_settled, draw_settled};
use agent::ItemStatus;
use gpui::TestAppContext;
use tcode_core::session::TurnMeta;

#[gpui::test]
fn host_notices_are_cards_and_lines_and_a_merged_entry_discloses_its_text_once(
    cx: &mut TestAppContext,
) {
    use gpui::{VisualTestContext, px, size};
    use tcode_core::session::SteeringStatus;

    let steer = |text: String, status| EntryContent::Steer {
        text,
        status,
        attachments: Vec::new(),
    };
    let results = "[orchestrate] thread a (\"First\") reported.\nResult (reported via report_result):\none\n\n[orchestrate] thread b (\"Second\") failed.\nthe provider closed";
    let mut timeline = Timeline::default();
    timeline.turns = vec![TurnMeta {
        running: true,
        ..TurnMeta::default()
    }];
    timeline.entries.extend([
        entry("user", user_item("go")),
        entry(
            "wake",
            steer(
                tcode_core::pull_request_watch::merged_message(5, "https://x/pull/5"),
                SteeringStatus::Accepted,
            ),
        ),
        entry("assistant", assistant("On it.")),
        entry("steer", steer("also do this".into(), SteeringStatus::Pending)),
        entry(
            "results",
            steer(results.into(), SteeringStatus::Pending),
        ),
        entry(
            "request",
            steer(
                "[orchestrate] thread c (\"Third\") is waiting for approval: command `rm -rf build` (approval_id: r1). Native options: []. The user answers in the child thread.".into(),
                SteeringStatus::Accepted,
            ),
        ),
        entry(
            "reminder",
            steer(
                tcode_core::notice::CHILD_REPORT_REMINDER.into(),
                SteeringStatus::Accepted,
            ),
        ),
        entry(
            "watch",
                steer(
                    format!(
                        "{}{} idle",
                        tcode_core::notice::CONTROL_CALLBACK_PREFIX,
                        tcode_core::notice::control_header("worker", None, "Worker")
                    ),
                    SteeringStatus::Pending,
                ),
            ),
        ]);

    let (workspace_store, window_state, session_id) = seed_chat(cx, timeline);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (_view, cx) = crate::chat::tests::add_chat_window(cx, |window, cx| {
        ChatView::new(workspace_store, window_state, Some(session_id), window, cx)
    });
    let cx: &mut VisualTestContext = cx;
    cx.simulate_resize(size(px(1_024.), px(1_400.)));
    draw_settled(cx);

    assert!(
        cx.debug_bounds("pull-request-update-wake").is_some(),
        "the watch's wake is not its card"
    );
    for card in [
        "callback-card-orchestrate-callback-results-0",
        "callback-card-orchestrate-callback-results-1",
        "callback-card-orchestrate-callback-request-0",
    ] {
        assert!(cx.debug_bounds(card).is_some(), "{card} is not a card");
    }
    assert!(
        cx.debug_bounds("callback-card-gone-orchestrate-callback-request-0")
            .is_some(),
        "a request no child waits on does not say so"
    );
    assert!(
        cx.debug_bounds("callback-approval-orchestrate-callback-request-0-cancel")
            .is_none(),
        "a request no child waits on is offered an answer"
    );
    for bubble in [
        "user-bubble-wake",
        "user-bubble-results",
        "user-bubble-request",
        "user-bubble-reminder",
        "user-bubble-watch",
    ] {
        assert!(cx.debug_bounds(bubble).is_none(), "{bubble} is a bubble");
    }
    assert!(
        cx.debug_bounds("activity-report-reminder-reminder")
            .is_some(),
        "Tcode's reminder is not a line"
    );
    assert!(
        cx.debug_bounds("activity-actor-control-wake-watch-0")
            .is_some(),
        "the wake does not name the thread it watched"
    );
    assert!(
        cx.debug_bounds("received-orchestrate-callback-results-0-toggle")
            .is_none(),
        "a callback merged with a later one carries its own copy of the text"
    );
    let toggle = cx
        .debug_bounds("received-orchestrate-callback-results-1-toggle")
        .expect("the last merged callback does not disclose what the agent received");
    cx.simulate_click(toggle.center(), gpui::Modifiers::default());
    draw_settled(cx);
    let copy = cx
        .debug_bounds("received-orchestrate-callback-results-1-copy")
        .expect("the disclosure does not open");
    cx.simulate_click(copy.center(), gpui::Modifiers::default());
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some(results),
        "the disclosure does not hold the whole stored text"
    );
}

fn open_recorded(
    cx: &mut TestAppContext,
    threads: Vec<(tcode_core::project::SessionMeta, Vec<agent::AgentEvent>)>,
) -> (
    gpui::Entity<crate::store::WorkspaceStore>,
    gpui::Entity<ChatView>,
    &mut gpui::VisualTestContext,
) {
    cx.update(crate::markdown::init);
    let shown = threads.last().expect("a thread to show").0.id.clone();
    let mut live = crate::test_client::LiveHost::with_services(
        cx,
        "recorded-thread",
        tcode_runtime::pipe::HostServices::default(),
        |disk, _| {
            for (meta, log) in threads {
                record_thread(disk, &meta, log);
            }
        },
    );
    let store = live.store.clone();
    store.update(cx, |store, cx| store.show_alone(shown.clone(), cx));
    live.wait_until(cx, "the thread's timeline", |cx| {
        store.read_with(cx, |store, cx| {
            !store.chat_loading_for(Some(&shown), cx)
                && store.session_status_for(Some(&shown), cx).is_some()
        })
    });
    cx.on_quit(move || drop(live));
    let window_state = cx.new(|_| crate::window_state::WindowState::default());
    let (chat, window) = open_chat(cx, false, store.clone(), window_state, shown);
    (store, chat, window)
}

fn turn_of(id: &str, items: Vec<agent::AgentEvent>) -> Vec<agent::AgentEvent> {
    std::iter::once(agent::AgentEvent::TurnStarted { turn_id: id.into() })
        .chain(items)
        .chain([agent::AgentEvent::TurnCompleted {
            turn_id: id.into(),
            status: agent::TurnStatus::Completed,
            usage: None,
        }])
        .collect()
}

fn done(id: &str, content: ItemContent) -> agent::AgentEvent {
    agent::AgentEvent::ItemCompleted(agent::ThreadItem {
        id: id.into(),
        parent_item_id: None,
        content,
    })
}

#[gpui::test]
fn a_message_another_thread_put_in_is_a_card_never_a_user_bubble(cx: &mut TestAppContext) {
    let lead = thread_meta(None);
    let mut child = thread_meta(None);
    child.parent_session_id = Some(lead.id.clone());
    let user = |id: &str, text: &str| {
        done(
            id,
            ItemContent::UserMessage {
                text: text.into(),
                attachments: Vec::new(),
            },
        )
    };
    let log = [
        turn_of("first", vec![user("brief", "Survey the parser.")]),
        turn_of("second", vec![user("later", "Write the table.")]),
    ]
    .concat();
    let (_, _, cx) = open_recorded(cx, vec![(lead, Vec::new()), (child, log)]);
    for id in ["brief", "later"] {
        assert!(
            cx.debug_bounds(format!("callback-card-message-{id}").leak())
                .is_some(),
            "{id} is not a message card"
        );
        assert!(
            cx.debug_bounds(format!("user-bubble-{id}").leak())
                .is_none(),
            "{id} is drawn as the user's own message"
        );
    }
}

fn handed_to_executor(message: &str) -> agent::AgentEvent {
    use agent::{DualRelay, DualRole, ProviderKind};
    agent::AgentEvent::ProviderRelay {
        from_provider: ProviderKind::ClaudeCode,
        from_model: Some("lead".into()),
        to_provider: ProviderKind::Codex,
        to_model: Some("executor".into()),
        prompt: Some(message.into()),
        moved_from: None,
        left: None,
        dual: Some(DualRelay {
            id: "moved".into(),
            pair: "pair".into(),
            from: DualRole::Lead,
            to: DualRole::Executor,
            note: Some("Write the table.".into()),
            whole: true,
            restarted: false,
            known_tokens: None,
            idle_ms: None,
        }),
    }
}

#[gpui::test]
fn a_hand_over_is_one_row_with_or_without_a_move(cx: &mut TestAppContext) {
    let message =
        tcode_core::dual::hand_over_message(agent::DualRole::Executor, Some("Write the table."));
    let told = |id: &str| done(id, ItemContent::user(message.clone(), Vec::new()));
    let log = [
        turn_of(
            "first",
            vec![handed_to_executor(&message), told("after-move")],
        ),
        turn_of("second", vec![told("alone")]),
    ]
    .concat();
    let (_, _, cx) = open_recorded(cx, vec![(thread_meta(None), log)]);
    let mut shows = |selector: &str| cx.debug_bounds(selector.to_owned().leak()).is_some();
    assert!(shows("relay-brief-moved"));
    assert!(!shows("relay-brief-after-move"), "the note is told twice");
    assert!(shows("relay-brief-alone"));
    for id in ["after-move", "alone"] {
        assert!(
            !shows(&format!("user-bubble-{id}")),
            "{id} is drawn as the user's own message"
        );
    }
}

#[gpui::test]
fn a_turn_is_held_to_the_model_that_had_it_once_the_other_is_seated(cx: &mut TestAppContext) {
    use agent::{DualRole, ProviderKind};
    let seat = |model: &str| tcode_protocol::DualSeat {
        provider: ProviderKind::Codex,
        profile_id: None,
        model: Some(model.into()),
        effort: None,
    };
    let mut meta = thread_meta(None);
    meta.id = THREAD.into();
    meta.dual = serde_json::from_value(serde_json::json!({
        "id": "pair", "role": "executor", "other": {"provider": "codex", "model": "lead"},
    }))
    .unwrap();
    let mut thread = ScriptedThread::new(cx, qa_turns(1, 1), 0, false);
    thread.host.seed_index(vec![], vec![meta]);
    thread.status.requested_model = Some("executor".into());
    thread.status.dual = Some(tcode_protocol::DualStatus {
        role: DualRole::Executor,
        lead: seat("lead"),
        executor: seat("executor"),
    });
    thread.host.seed_status(thread.status.clone());
    let (_, cx) = thread.open(cx);
    let store = thread.store.clone();
    let model_of = |turn: usize, cx: &mut gpui::VisualTestContext| {
        store.read_with(cx, |store, cx| {
            store.chat_requested_model_for(Some(THREAD), turn, cx)
        })
    };
    assert_eq!(model_of(0, cx).as_deref(), Some("lead"));

    thread.stream(turn_of("second", vec![handed_to_executor("Go on.")]));
    thread.deliver(cx);
    assert_eq!(model_of(1, cx).as_deref(), Some("executor"));
}

#[gpui::test]
fn a_message_another_thread_put_in_stays_short_until_shown_in_full(cx: &mut TestAppContext) {
    let lead = thread_meta(None);
    let mut child = thread_meta(None);
    child.parent_session_id = Some(lead.id.clone());
    let user = |id: &str, text: String| {
        done(
            id,
            ItemContent::UserMessage {
                text,
                attachments: Vec::new(),
            },
        )
    };
    let long = (1..=5)
        .map(|step| format!("- Step {step}: survey the parser."))
        .collect::<Vec<_>>()
        .join("\n");
    let log = [
        turn_of("first", vec![user("brief", long)]),
        turn_of(
            "second",
            vec![user("later", "Write the table.\nKeep it short.".into())],
        ),
    ]
    .concat();
    let (_, _, cx) = open_recorded(cx, vec![(lead, Vec::new()), (child, log)]);
    draw_settled(cx);

    assert!(
        cx.debug_bounds("callback-card-toggle-message-later")
            .is_none(),
        "a message that fits offers to show more of itself"
    );
    let body = "callback-card-body-message-brief";
    let cut = cx
        .debug_bounds(body)
        .expect("the long message's body")
        .size
        .height;
    click_settled(cx, "callback-card-toggle-message-brief");
    let whole = cx
        .debug_bounds(body)
        .expect("the long message's body")
        .size
        .height;
    assert!(
        whole > cut,
        "a message of five lines is not cut until it is shown in full"
    );
}

#[gpui::test]
fn only_control_actions_no_other_row_tells_are_drawn(cx: &mut TestAppContext) {
    let thread = thread_meta(None);
    let action = |actor: &str, key: &str, message_id: Option<&str>| {
        agent::AgentEvent::ControlAction(agent::ControlAction {
            actor_thread_id: actor.into(),
            actor_title: format!("{actor} title"),
            actor_machine: None,
            action: key.into(),
            detail: None,
            message_id: message_id.map(str::to_owned),
            due: None,
            delivery: None,
            terminal: None,
            text: None,
            command: None,
            cut: None,
        })
    };
    let sent = done(
        "send",
        ItemContent::ToolCall {
            name: "mcp__tcode_control__send_message".into(),
            input: serde_json::json!({"thread_ids": ["peer"], "text": "Keep the old bindings."}),
            output: Some(
                r#"{"results":[{"target":"peer","outcome":"applied","reason":"queued"}]}"#.into(),
            ),
            status: ItemStatus::Completed,
            image_reads: Vec::new(),
            family: None,
            workflow: None,
        },
    );
    let log = [
        turn_of(
            "told",
            vec![
                sent,
                action(&thread.id, tcode_core::control::action::SEND_QUEUED, None),
            ],
        ),
        turn_of(
            "untold",
            vec![action(
                &thread.id,
                tcode_core::control::action::INTERRUPT,
                None,
            )],
        ),
        turn_of(
            "lost",
            vec![action(
                "peer",
                tcode_core::control::action::SEND_QUEUED,
                Some("gone"),
            )],
        ),
    ]
    .concat();
    let id = thread.id.clone();
    let (store, _, cx) = open_recorded(cx, vec![(thread, log)]);
    let recorded: Vec<(String, String, String)> = store.read_with(cx, |store, cx| {
        store
            .with_timeline_for(
                Some(&id),
                |timeline| {
                    timeline
                        .entries
                        .iter()
                        .filter_map(|entry| match &entry.content {
                            EntryContent::ControlAction(action) => Some((
                                entry.id.clone(),
                                action.actor_thread_id.clone(),
                                action.action.clone(),
                            )),
                            _ => None,
                        })
                        .collect()
                },
                cx,
            )
            .unwrap_or_default()
    });
    let entry_of = |actor: &str, key: &str| {
        recorded
            .iter()
            .find(|(_, by, done)| by == actor && done == key)
            .map(|(entry, _, _)| entry.clone())
            .expect("the action is recorded")
    };
    let told = entry_of(&id, tcode_core::control::action::SEND_QUEUED);
    assert!(
        cx.debug_bounds(format!("activity-{told}").leak()).is_none(),
        "a thread's own send is told twice"
    );
    let untold = entry_of(&id, tcode_core::control::action::INTERRUPT);
    assert!(
        cx.debug_bounds(format!("activity-{untold}").leak())
            .is_some(),
        "a thread's own action no row tells is hidden"
    );
    assert!(
        cx.debug_bounds(format!("activity-actor-{untold}").leak())
            .is_none(),
        "a thread's own action names the thread as someone else"
    );
    let lost = entry_of("peer", tcode_core::control::action::SEND_QUEUED);
    assert!(
        cx.debug_bounds(format!("activity-lost-{lost}").leak())
            .is_some(),
        "a message that never arrived is not reported"
    );
}

#[gpui::test]
fn a_receipt_in_the_senders_thread_replaces_what_the_send_result_promised(cx: &mut TestAppContext) {
    use crate::chat::timeline::outbound::SendState;
    use tcode_core::session::DeliveryHow;
    let thread = thread_meta(None);
    let sent = done(
        "send",
        ItemContent::ToolCall {
            name: "mcp__tcode_control__send_message".into(),
            input: serde_json::json!({"thread_ids": ["peer"], "text": "Rebase on main."}),
            output: Some(
                serde_json::json!({"results": [{
                    "target": "peer",
                    "outcome": "applied",
                    "reason": "queued",
                    "delivery": "queued",
                    "message_id": "m1",
                }]})
                .to_string(),
            ),
            status: ItemStatus::Completed,
            image_reads: Vec::new(),
            family: None,
            workflow: None,
        },
    );
    let delivered = agent::AgentEvent::ControlAction(agent::ControlAction {
        actor_thread_id: "peer".into(),
        actor_title: "peer title".into(),
        actor_machine: None,
        action: tcode_core::control::action::MESSAGE_DELIVERED.into(),
        detail: None,
        message_id: Some("m1".into()),
        due: None,
        delivery: Some(DeliveryHow::AfterTurn),
        terminal: None,
        text: None,
        command: None,
        cut: None,
    });
    let log = [turn_of("sending", vec![sent]), vec![delivered]].concat();
    let id = thread.id.clone();
    let (store, chat, cx) = open_recorded(cx, vec![(thread, log)]);
    let entry = store
        .read_with(cx, |store, cx| {
            store.with_timeline_for(
                Some(&id),
                |timeline| {
                    timeline
                        .entries
                        .iter()
                        .find(|entry| entry.id == "send")
                        .cloned()
                },
                cx,
            )
        })
        .flatten()
        .expect("the send is recorded");
    let call = crate::chat::tools::threads::outbound(&entry).expect("the send is an outbound row");
    let states = chat.read_with(cx, |chat, cx| chat.timeline.read(cx).states(&call, cx));
    assert!(
        matches!(
            states.as_slice(),
            [SendState::Delivered {
                how: Some(DeliveryHow::AfterTurn),
                ..
            }]
        ),
        "{states:?}"
    );
}

#[gpui::test]
fn a_running_command_subscribes_to_the_screen_at_its_width_until_closed(cx: &mut TestAppContext) {
    use gpui::{VisualTestContext, px, size};
    use tcode_protocol::Topic;

    let mut threads = seed_two_threads(cx, Timeline::default(), Timeline::default());
    cx.update(|cx| cx.set_reduce_motion(true));
    let turn = scripted_turn(
        &threads.scripts,
        &mut threads.live.driver,
        &threads.first.clone(),
        agent::ProviderKind::ClaudeCode,
        cx,
    );
    for event in [
        agent::AgentEvent::TurnStarted {
            turn_id: "turn".into(),
        },
        agent::AgentEvent::ItemStarted(agent::ThreadItem {
            id: "run".into(),
            parent_item_id: None,
            content: ItemContent::CommandExecution {
                command: "make".into(),
                input: Vec::new(),
                output: String::new(),
                exit_code: None,
                status: ItemStatus::InProgress,
            },
        }),
    ] {
        turn.1.try_send(event).unwrap();
    }
    let TwoThreads {
        store,
        mut live,
        first: session_id,
        second: other_id,
        ..
    } = threads;
    live.wait_until(cx, "the running command", |cx| {
        store.read_with(cx, |store, cx| {
            store
                .with_timeline_for(
                    store.sole_thread().as_deref(),
                    |timeline| timeline.entries.iter().any(|entry| entry.id == "run"),
                    cx,
                )
                .unwrap_or(false)
        })
    });
    let window_state = cx.new(|_| WindowState::default());
    let (_, cx) = crate::chat::tests::add_chat_window(cx, |window, cx| {
        ChatView::new(
            store.clone(),
            window_state,
            Some(session_id.clone()),
            window,
            cx,
        )
    });
    let cx: &mut VisualTestContext = cx;
    cx.simulate_resize(size(px(1_024.), px(900.)));

    let link = live.driver.link.clone();
    let output_topics = || {
        link.subscribed_topics()
            .into_iter()
            .filter_map(|topic| match topic {
                Topic::CommandOutput {
                    session_id,
                    item_id,
                    cols,
                } => Some((session_id, item_id, cols)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let watched = |cx: &mut VisualTestContext| {
        store.read_with(cx, |store, cx| {
            store
                .command_output_for(store.sole_thread().as_deref(), "run", cx)
                .and_then(|output| output.watched())
        })
    };
    let frame = |cx: &mut VisualTestContext| {
        store.read_with(cx, |store, cx| {
            store
                .command_output_for(store.sole_thread().as_deref(), "run", cx)
                .and_then(|output| output.frame().cloned())
        })
    };
    let mut settle =
        |cx: &mut VisualTestContext, what: &str, ready: &dyn Fn(&mut VisualTestContext) -> bool| {
            live.driver.settle_until(cx, what, ready);
        };
    settle(cx, "the command row", &|cx| {
        cx.debug_bounds("activity-row-run").is_some()
    });
    if cx.debug_bounds("activity-detail").is_none() {
        let row = cx.debug_bounds("activity-row-run").unwrap();
        cx.simulate_click(row.center(), gpui::Modifiers::default());
    }
    settle(cx, "the panel to measure its width", &|cx| {
        watched(cx).is_some()
    });
    let cols = watched(cx).unwrap();
    let subscribed = vec![(session_id.clone(), "run".to_string(), cols)];
    assert_eq!(output_topics(), subscribed);

    for text in ["10%\n", "100%\n"] {
        turn.1
            .try_send(agent::AgentEvent::Delta {
                item_id: "run".into(),
                kind: agent::DeltaKind::CommandOutput,
                text: text.into(),
            })
            .unwrap();
        settle(cx, "one host turn", &|_| true);
        assert_eq!(output_topics(), subscribed, "growth re-subscribed");
    }
    settle(cx, "the screen after the last growth", &|cx| {
        frame(cx).is_some_and(|frame| frame.cols == cols)
    });
    assert_eq!(output_topics(), subscribed);

    cx.simulate_resize(size(px(600.), px(900.)));
    settle(cx, "the narrower screen", &|cx| {
        watched(cx).is_some_and(|watched| watched < cols)
            && frame(cx).is_some_and(|frame| Some(frame.cols) == watched(cx))
    });
    let narrower = watched(cx).unwrap();
    assert_eq!(
        output_topics(),
        vec![(session_id.clone(), "run".to_string(), narrower)]
    );

    let header = cx.debug_bounds("activity-row-run").expect("command row");
    cx.simulate_click(header.center(), gpui::Modifiers::default());
    settle(cx, "the collapsed panel to release its screen", &|_| {
        output_topics().is_empty()
    });
    let header = cx.debug_bounds("activity-row-run").expect("command row");
    cx.simulate_click(header.center(), gpui::Modifiers::default());
    settle(cx, "the reopened panel", &|_| output_topics().len() == 1);

    store.update(cx, |store, cx| store.show_alone(other_id, cx));
    settle(cx, "leaving the thread", &|_| output_topics().is_empty());
    live.shutdown(cx);
}

fn two_turn_timeline(
    turns: usize,
    checkpoint_prefix: &str,
    status: Option<agent::TurnStatus>,
) -> Timeline {
    let mut timeline = Timeline::default();
    timeline.turns = (0..turns)
        .map(|index| TurnMeta {
            provider_checkpoint_id: Some(format!("{checkpoint_prefix}-{index}")),
            status,
            ..TurnMeta::default()
        })
        .collect();
    for (index, reply) in ["One.", "Two."].into_iter().take(turns).enumerate() {
        let user_text = if index == 0 { "first" } else { "second" };
        timeline.entries.extend([
            at_turn(entry(&format!("user-{index}"), user_item(user_text)), index),
            at_turn(
                entry(&format!("assistant-{index}"), assistant(reply)),
                index,
            ),
        ]);
    }
    timeline
}

fn open_chat(
    cx: &mut TestAppContext,
    dialogs: bool,
    store: gpui::Entity<crate::store::WorkspaceStore>,
    window_state: gpui::Entity<crate::window_state::WindowState>,
    session_id: String,
) -> (gpui::Entity<ChatView>, &mut gpui::VisualTestContext) {
    use gpui::{px, size};
    let build = |window: &mut gpui::Window, cx: &mut gpui::Context<ChatView>| {
        ChatView::new(store, window_state, Some(session_id), window, cx)
    };
    let (view, window) = if dialogs {
        crate::chat::tests::add_chat_window_hosting_dialogs(cx, build)
    } else {
        crate::chat::tests::add_chat_window(cx, build)
    };
    window.update(|_, cx| cx.set_reduce_motion(true));
    window.simulate_resize(size(px(1_024.), px(700.)));
    draw_settled(window);
    (view, window)
}

fn hover_and_click(window: &mut gpui::VisualTestContext, hover: &str, click: &str) {
    use gpui::Modifiers;
    let target = window
        .debug_bounds(hover.to_owned().leak())
        .unwrap_or_else(|| panic!("missing {hover}"));
    window.simulate_mouse_move(target.center(), None, Modifiers::default());
    draw_settled(window);
    let trigger = window
        .debug_bounds(click.to_owned().leak())
        .unwrap_or_else(|| panic!("missing {click}"));
    window.simulate_click(trigger.center(), Modifiers::default());
    draw_settled(window);
}

fn open_rewind_panel(
    cx: &mut TestAppContext,
    store: gpui::Entity<crate::store::WorkspaceStore>,
    window_state: gpui::Entity<crate::window_state::WindowState>,
    session_id: String,
    turn: usize,
) -> (gpui::Entity<ChatView>, &mut gpui::VisualTestContext) {
    let (view, window) = open_chat(cx, true, store, window_state, session_id);
    hover_and_click(
        window,
        &format!("user-bubble-user-{turn}"),
        &format!("rewind-user-{turn}"),
    );
    (view, window)
}

fn shown_rewind_modes(window: &mut gpui::VisualTestContext) -> Vec<agent::RewindMode> {
    use agent::RewindMode;
    [
        RewindMode::FilesAndConversation,
        RewindMode::Conversation,
        RewindMode::Files,
    ]
    .into_iter()
    .filter(|mode| {
        window
            .debug_bounds(format!("rewind-option-{mode:?}").leak())
            .is_some()
    })
    .collect()
}

fn scripted_rewind_thread(
    cx: &mut TestAppContext,
    provider: agent::ProviderKind,
    events: Vec<agent::AgentEvent>,
) -> ScriptedThread {
    let mut thread = ScriptedThread::new(cx, events, 0, false);
    thread.status.provider = provider;
    thread.status.rewind = provider
        .caps()
        .rewind
        .map(|c| tcode_protocol::RewindStatus {
            modes: c.modes.to_vec(),
            first_turn_conversation: c.first_turn_conversation,
            steer_targets: c.steer_targets,
            later_history: c.later_history,
            preview: c.preview,
            restores_command_edits: c.restores_command_edits,
            last_hand_over: None,
            blocked: None,
            pending: None,
        });
    thread.host.seed_status(thread.status.clone());
    cx.run_until_parked();
    thread
}

#[gpui::test]
fn the_rewind_panel_offers_exactly_the_harness_rewind_modes(cx: &mut TestAppContext) {
    use agent::{ProviderKind, RewindMode};

    const ALL: [RewindMode; 3] = [
        RewindMode::FilesAndConversation,
        RewindMode::Conversation,
        RewindMode::Files,
    ];
    for (provider, turn, offered) in [
        (ProviderKind::ClaudeCode, 0, &ALL[..]),
        (ProviderKind::ClaudeCode, 1, &ALL[..]),
        (
            ProviderKind::OpenCode,
            0,
            &[RewindMode::FilesAndConversation, RewindMode::Conversation][..],
        ),
        (
            ProviderKind::OpenCode,
            1,
            &[RewindMode::FilesAndConversation, RewindMode::Conversation][..],
        ),
    ] {
        let timeline = two_turn_timeline(2, "msg_checkpoint", None);
        let thread = scripted_rewind_thread(cx, provider, log_of(&timeline));
        let window_state = cx.new(|_| WindowState::default());
        let (_view, window) =
            open_rewind_panel(cx, thread.store.clone(), window_state, THREAD.into(), turn);
        assert!(window.debug_bounds("rewind-panel").is_some());
        assert_eq!(
            shown_rewind_modes(window),
            offered,
            "{provider:?} turn {turn}"
        );
    }
}

#[gpui::test]
fn the_rewind_panel_drops_file_scopes_the_preview_finds_nothing_for(cx: &mut TestAppContext) {
    use agent::{
        AgentEvent, ProviderKind, RewindFile, RewindFiles, RewindMode, RewindPreview,
        RewindPreviewResult, SessionCommand,
    };

    for (files, offered) in [
        (Vec::new(), vec![RewindMode::Conversation]),
        (
            vec![RewindFile::path("src/main.rs")],
            vec![
                RewindMode::FilesAndConversation,
                RewindMode::Conversation,
                RewindMode::Files,
            ],
        ),
    ] {
        let timeline = two_turn_timeline(1, "checkpoint", None);
        let (store, window_state, session_id, mut live, scripted) = seed_chat_scripted(
            cx,
            log_of(&timeline),
            false,
            Some(ProviderKind::ClaudeCode),
            true,
        );
        let (commands, events) = scripted.unwrap();
        let (_view, window) = open_rewind_panel(cx, store.clone(), window_state, session_id, 0);
        assert!(window.debug_bounds("rewind-preview-checking").is_some());

        let mut asked = Vec::new();
        while asked.len() < 2 {
            if let SessionCommand::PreviewRewind {
                checkpoint_id,
                mode,
            } = live.driver.recv(window, &commands)
            {
                asked.push((checkpoint_id, mode));
            }
        }
        for (checkpoint_id, mode) in asked {
            assert_eq!(checkpoint_id, "checkpoint-0");
            events
                .try_send(AgentEvent::RewindPreviewed {
                    checkpoint_id,
                    mode,
                    result: RewindPreviewResult::Ready(RewindPreview {
                        files: RewindFiles {
                            files: files.clone(),
                            insertions: Some(3),
                            deletions: Some(1),
                            skipped_links: 0,
                        },
                        conflicts: Vec::new(),
                    }),
                })
                .unwrap();
        }
        live.driver
            .settle_until(window, "the previews' answers", |window| {
                window.debug_bounds("rewind-preview-checking").is_none()
                    && shown_rewind_modes(window) == offered
            });
        assert_eq!(
            window.debug_bounds("rewind-preview-files").is_some(),
            !files.is_empty(),
            "the files the default scope restores"
        );
    }
}

#[gpui::test]
fn a_plan_is_decided_on_its_block_and_answered_in_words_from_the_composer(cx: &mut TestAppContext) {
    use gpui::{Modifiers, VisualTestContext, px, size};

    cx.update(|cx| cx.set_reduce_motion(true));
    let (store, window_state, session_id, mut live, scripted) = seed_chat_scripted(
        cx,
        log_of(&Timeline::default()),
        false,
        Some(agent::ProviderKind::ClaudeCode),
        true,
    );
    let (commands, events) = scripted.expect("the provider is scripted");
    live.command(
        cx,
        tcode_protocol::Command::SendTurn {
            session_id: session_id.clone(),
            text: "Plan it first".into(),
            attachment_paths: Vec::new(),
        },
    );
    while !matches!(
        live.driver.recv(cx, &commands),
        agent::SessionCommand::SendTurn { .. }
    ) {}
    let (chat, cx) = crate::chat::tests::add_chat_window(cx, |window, cx| {
        ChatView::new(
            store.clone(),
            window_state,
            Some(session_id.clone()),
            window,
            cx,
        )
    });
    let cx: &mut VisualTestContext = cx;
    cx.simulate_resize(size(px(1_024.), px(800.)));
    let propose = |id: &str, request: &str| {
        let markdown = format!("# Plan {id}\n\n1. Write hello.txt");
        for event in [
            agent::AgentEvent::ItemStarted(agent::ThreadItem {
                id: id.into(),
                parent_item_id: None,
                content: ItemContent::Plan {
                    markdown: markdown.clone(),
                },
            }),
            agent::AgentEvent::ApprovalRequested(agent::ApprovalRequest {
                id: request.into(),
                turn_id: None,
                parent_item_id: None,
                kind: agent::ApprovalKind::Plan {
                    item_id: id.into(),
                    markdown,
                },
                reason: None,
                blocked_path: None,
                options: vec![
                    agent::ApprovalOption {
                        id: "allow".into(),
                        label: "Approve".into(),
                        kind: agent::ApprovalOptionKind::AllowOnce,
                    },
                    agent::ApprovalOption {
                        id: "deny".into(),
                        label: "Keep planning".into(),
                        kind: agent::ApprovalOptionKind::RejectOnce,
                    },
                ],
            }),
        ] {
            events.try_send(event).expect("provider event");
        }
    };
    let decided = |driver: &mut crate::store::tests::LocalHostDriver,
                   cx: &mut VisualTestContext| loop {
        if let agent::SessionCommand::RespondApproval {
            request_id,
            decision,
        } = driver.recv(cx, &commands)
        {
            return (request_id, decision);
        }
    };

    propose("plan-1", "decide-1");
    live.driver
        .settle_until(cx, "the first plan's decision", |cx| {
            cx.debug_bounds("plan-decision").is_some()
        });
    assert!(
        cx.debug_bounds("approval-header").is_none(),
        "a plan is decided on its block, not in the composer"
    );
    let approve = cx
        .debug_bounds("plan-option-allow")
        .expect("approve button");
    cx.simulate_click(approve.center(), Modifiers::default());
    assert_eq!(
        decided(&mut live.driver, cx),
        (
            "decide-1".to_string(),
            agent::ApprovalDecision::Option("allow".into())
        )
    );
    live.driver
        .settle_until(cx, "the first plan answered", |cx| {
            cx.debug_bounds("plan-decision").is_none()
        });

    propose("plan-2", "decide-2");
    live.driver
        .settle_until(cx, "the second plan's decision", |cx| {
            cx.debug_bounds("plan-decision").is_some()
        });
    chat.update_in(cx, |chat, window, cx| chat.focus_composer(window, cx));
    cx.simulate_input("Split step one");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        decided(&mut live.driver, cx),
        (
            "decide-2".to_string(),
            agent::ApprovalDecision::Feedback("Split step one".into())
        )
    );
}

#[gpui::test]
fn a_childs_requests_are_answered_on_its_leads_cards(cx: &mut TestAppContext) {
    use gpui::{Modifiers, px, size};

    cx.update(crate::markdown::init);
    cx.update(|cx| cx.set_reduce_motion(true));
    let lead = thread_meta(None);
    let mut child = thread_meta(None);
    child.parent_session_id = Some(lead.id.clone());
    let scripts = tcode_runtime::app::Scripts::default();
    let services = tcode_runtime::pipe::HostServices {
        provider_launcher: scripts.launcher(),
        ..Default::default()
    };
    let mut live =
        crate::test_client::LiveHost::with_services(cx, "child-requests", services, |disk, _| {
            record_thread(disk, &lead, []);
            record_thread(disk, &child, []);
        });
    let store = live.store.clone();
    store.update(cx, |store, cx| store.show_alone(lead.id.clone(), cx));
    let _lead_turn = scripted_turn(
        &scripts,
        &mut live.driver,
        &lead.id,
        agent::ProviderKind::ClaudeCode,
        cx,
    );
    store.update(cx, |store, cx| store.open_thread(&child.id, cx));
    live.wait_until(cx, "the child's status", |cx| {
        store.read_with(cx, |store, cx| {
            store.session_status_for(Some(&child.id), cx).is_some()
        })
    });
    let (child_commands, child_events) = scripted_turn(
        &scripts,
        &mut live.driver,
        &child.id,
        agent::ProviderKind::ClaudeCode,
        cx,
    );
    child_events
        .try_send(agent::AgentEvent::ApprovalRequested(
            agent::ApprovalRequest {
                id: "ask-1".into(),
                turn_id: None,
                parent_item_id: None,
                kind: agent::ApprovalKind::ExecCommand {
                    command: "rm -rf build".into(),
                    cwd: None,
                    description: None,
                },
                reason: None,
                blocked_path: None,
                options: vec![
                    agent::ApprovalOption {
                        id: "allow".into(),
                        label: "Allow once".into(),
                        kind: agent::ApprovalOptionKind::AllowOnce,
                    },
                    agent::ApprovalOption {
                        id: "deny".into(),
                        label: "Reject".into(),
                        kind: agent::ApprovalOptionKind::RejectOnce,
                    },
                ],
            },
        ))
        .unwrap();
    let window_state = cx.new(|_| crate::window_state::WindowState::default());
    let (_chat, cx) = crate::chat::tests::add_chat_window(cx, |window, cx| {
        ChatView::new(
            store.clone(),
            window_state,
            Some(lead.id.clone()),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1_024.), px(800.)));
    let callback = |nth: usize, cx: &mut gpui::VisualTestContext| -> Option<&'static str> {
        store
            .read_with(cx, |store, cx| {
                store.with_timeline_for(
                    Some(&lead.id),
                    |timeline| {
                        timeline
                            .entries
                            .iter()
                            .filter(|entry| {
                                matches!(
                                    user_notice(&entry.content),
                                    Some(HostNotice::Orchestrate(_))
                                )
                            })
                            .nth(nth)
                            .map(|entry| format!("orchestrate-callback-{}-0", entry.id))
                    },
                    cx,
                )
            })
            .flatten()
            .map(|key| &*key.leak())
    };
    live.driver
        .settle_until(cx, "the child's approval in the lead", |cx| {
            callback(0, cx).is_some()
        });
    let card = callback(0, cx).unwrap();
    let option: &'static str = format!("callback-approval-{card}-option-allow").leak();
    live.driver
        .settle_until(cx, "the child's approval on the lead's card", |cx| {
            cx.debug_bounds(option).is_some()
        });
    let allow = cx.debug_bounds(option).unwrap();
    cx.simulate_click(allow.center(), Modifiers::default());
    loop {
        if let agent::SessionCommand::RespondApproval {
            request_id,
            decision,
        } = live.driver.recv(cx, &child_commands)
        {
            assert_eq!(
                (request_id.as_str(), decision),
                ("ask-1", agent::ApprovalDecision::Option("allow".into()))
            );
            break;
        }
    }
    let settled: &'static str = format!("callback-card-settled-{card}").leak();
    live.driver.settle_until(cx, "the approval answered", |cx| {
        cx.debug_bounds(settled).is_some()
    });
    assert!(
        cx.debug_bounds(option).is_none(),
        "an answered approval is offered again"
    );

    child_events
        .try_send(agent::AgentEvent::UserInputRequested {
            request_id: "ask-2".into(),
            parent_item_id: None,
            questions: vec![agent::UserInputQuestion {
                id: "lang".into(),
                header: "Language".into(),
                question: "Which language?".into(),
                options: vec![
                    agent::UserInputOption {
                        label: "Rust".into(),
                        description: String::new(),
                    },
                    agent::UserInputOption {
                        label: "Go".into(),
                        description: String::new(),
                    },
                ],
                multi_select: false,
                prefill: None,
                optional: false,
            }],
            delivery: agent::UserInputDelivery::Blocking,
        })
        .unwrap();
    live.driver
        .settle_until(cx, "the child's question in the lead", |cx| {
            callback(1, cx).is_some()
        });
    let card = callback(1, cx).unwrap();
    let rust: &'static str = format!("callback-card-option-{card}-0").leak();
    live.driver
        .settle_until(cx, "the child's question on the lead's card", |cx| {
            cx.debug_bounds(rust).is_some()
        });
    let choose = cx.debug_bounds(rust).unwrap();
    cx.simulate_click(choose.center(), Modifiers::default());
    let answers = loop {
        if let agent::SessionCommand::RespondUserInput {
            request_id,
            answers,
        } = live.driver.recv(cx, &child_commands)
        {
            assert_eq!(request_id, "ask-2");
            break answers;
        }
    };
    assert_eq!(
        serde_json::Value::Object(answers.clone()),
        serde_json::json!({"lang": "Rust"})
    );
    child_events
        .try_send(agent::AgentEvent::UserInputResolved {
            request_id: "ask-2".into(),
            answers,
        })
        .unwrap();
    let settled: &'static str = format!("callback-card-settled-{card}").leak();
    live.driver.settle_until(cx, "the question answered", |cx| {
        cx.debug_bounds(settled).is_some()
    });
    assert!(
        cx.debug_bounds(rust).is_none(),
        "an answered question is offered again"
    );
}

#[gpui::test]
fn a_finished_turn_offers_its_fork_beside_the_answer(cx: &mut TestAppContext) {
    use agent::{ProviderKind, TurnStatus};
    use gpui::Modifiers;

    cx.update(|cx| cx.set_reduce_motion(true));
    for (provider, running, offered) in [
        (ProviderKind::ClaudeCode, false, true),
        (ProviderKind::Pi, false, true),
        (ProviderKind::Cursor, false, false),
        (ProviderKind::ClaudeCode, true, false),
    ] {
        let timeline = two_turn_timeline(
            if running { 1 } else { 2 },
            "checkpoint",
            Some(TurnStatus::Completed),
        );
        let (store, window_state, session_id, mut live, scripted) =
            seed_chat_scripted(cx, log_of(&timeline), false, Some(provider), running);
        let mut user = "user-1".to_owned();
        if let Some((commands, events)) = &scripted {
            live.command(
                cx,
                tcode_protocol::test_support::cmd::send(&session_id, "second"),
            );
            let delivery_id = loop {
                if let agent::SessionCommand::SendTurn { delivery_id, .. } =
                    live.driver.recv(cx, commands)
                {
                    break delivery_id;
                }
            };
            for event in [
                agent::AgentEvent::TurnAccepted { delivery_id },
                agent::test_support::ev::turn_started("turn-1"),
                agent::AgentEvent::ItemStarted(agent::test_support::item::assistant(
                    "assistant-1",
                    "Two.",
                )),
            ] {
                events.try_send(event).unwrap();
            }
            let sent = |cx: &TestAppContext| {
                store.read_with(cx, |store, cx| {
                    store
                        .with_timeline_for(
                            Some(session_id.as_str()),
                            |timeline| {
                                let last = timeline.entries.last()?;
                                (last.id == "assistant-1").then(|| {
                                    timeline.entries.iter().rev().find_map(|entry| {
                                        crate::chat::model::user_content(&entry.content)
                                            .map(|_| entry.id.clone())
                                    })
                                })?
                            },
                            cx,
                        )
                        .flatten()
                })
            };
            live.wait_until(cx, "the running turn", |cx| sent(cx).is_some());
            user = sent(cx).unwrap();
        }
        let (_view, window) = open_chat(
            cx,
            true,
            store.clone(),
            window_state.clone(),
            session_id.clone(),
        );
        let bubble = window
            .debug_bounds(format!("user-bubble-{user}").leak())
            .expect("the user bubble is drawn");
        window.simulate_mouse_move(bubble.center(), None, Modifiers::default());
        draw_settled(window);
        assert!(window.debug_bounds(format!("fork-{user}").leak()).is_none());
        if let Some(copy) = window.debug_bounds("copy-assistant:assistant-1") {
            window.simulate_mouse_move(copy.center(), None, Modifiers::default());
            draw_settled(window);
        }
        assert_eq!(
            window.debug_bounds("fork-assistant-1").is_some(),
            offered,
            "{provider:?} running {running}"
        );
        if !offered {
            continue;
        }
        hover_and_click(window, "copy-assistant:assistant-0", "fork-assistant-0");
        assert!(
            window.update(|window, cx| crate::overlay::dialog_open(window, cx)),
            "the fork asks first"
        );
        window.simulate_keystrokes("enter");
        let fork = |cx: &App| {
            store
                .read(cx)
                .sidebar_sessions()
                .iter()
                .find(|meta| meta.fork_origin.is_some())
                .map(|meta| meta.id.clone())
        };
        live.wait_until(window, "the fork", |cx| cx.update(|cx| fork(cx).is_some()));
        let fork_id = window.update(|_, cx| fork(cx)).unwrap();
        window.update(|_, cx| store.update(cx, |store, cx| store.show_alone(fork_id.clone(), cx)));
        let (_view, window) = open_chat(cx, false, store.clone(), window_state, fork_id);
        live.driver
            .settle_until(window, "the fork's source", |window| {
                window.debug_bounds("fork-origin").is_some()
            });
    }
}

#[gpui::test]
fn a_rewind_divider_offers_what_its_harness_keeps(cx: &mut TestAppContext) {
    use agent::test_support::{ev, item};
    use agent::{LaterHistory, ProviderKind, RewindMode};
    use gpui::Modifiers;

    for (later_history, undo_token, sent_after, undo) in [
        (LaterHistory::Truncated, None, false, None),
        (
            LaterHistory::HiddenUntilNextSend,
            Some("revert"),
            false,
            Some("rewound-undo"),
        ),
        (
            LaterHistory::HiddenUntilNextSend,
            Some("revert"),
            true,
            None,
        ),
        (
            LaterHistory::Branch,
            Some("/sessions/original.jsonl"),
            false,
            Some("rewound-return"),
        ),
        (
            LaterHistory::Branch,
            Some("/sessions/original.jsonl"),
            true,
            Some("rewound-open-branch"),
        ),
    ] {
        let mut events: Vec<_> = (0..2)
            .flat_map(|i| {
                [
                    ev::completed(item::user(&format!("user-{i}"), &format!("prompt {i}"))),
                    agent::AgentEvent::TurnCheckpoint {
                        turn_id: format!("turn-{i}"),
                        checkpoint_id: format!("checkpoint-{i}"),
                    },
                    ev::turn_done(&format!("turn-{i}")),
                ]
            })
            .collect();
        events.push(agent::AgentEvent::RewindCompleted {
            checkpoint_id: "checkpoint-1".into(),
            mode: RewindMode::Conversation,
            prefill: None,
            prefill_attachments: Vec::new(),
            later_history,
            files: None,
            incomplete: None,
            undo_token: undo_token.map(str::to_owned),
        });
        if sent_after {
            events.push(ev::completed(item::user("user-after", "sent after")));
        }
        let thread = scripted_rewind_thread(cx, ProviderKind::OpenCode, events);
        let workspace_store = thread.store.clone();
        let window_state = cx.new(|_| WindowState::default());
        let (_view, window) = open_chat(
            cx,
            false,
            workspace_store.clone(),
            window_state,
            THREAD.into(),
        );
        let divider = workspace_store
            .read_with(window, |store, cx| {
                store.with_timeline_for(
                    store.sole_thread().as_deref(),
                    |timeline| {
                        timeline
                            .entries
                            .iter()
                            .rev()
                            .find(|entry| matches!(entry.content, EntryContent::Rewound(_)))
                            .map(|entry| entry.id.clone())
                    },
                    cx,
                )
            })
            .flatten()
            .expect("the rewind's divider");
        let toggle = window
            .debug_bounds(format!("rewound-toggle-{divider}").leak())
            .unwrap_or_else(|| panic!("{later_history:?}: the removed turn can be read"));
        for action in ["rewound-undo", "rewound-return", "rewound-open-branch"] {
            assert_eq!(
                window
                    .debug_bounds(format!("{action}-{divider}").leak())
                    .is_some(),
                undo == Some(action),
                "{later_history:?}: {action}"
            );
        }
        assert!(
            window
                .debug_bounds(format!("rewound-removed-{divider}").leak())
                .is_none(),
            "the removed turn is folded"
        );
        window.simulate_click(toggle.center(), Modifiers::default());
        draw_settled(window);
        assert!(
            window
                .debug_bounds(format!("rewound-removed-{divider}").leak())
                .is_some()
        );
    }
}

#[gpui::test]
fn an_earlier_running_command_stays_visible_after_interim_prose_and_opens_on_click(
    cx: &mut TestAppContext,
) {
    use gpui::{Modifiers, VisualTestContext, px, size};

    let command = |status| agent::ThreadItem {
        id: "cmd-long".into(),
        parent_item_id: None,
        content: ItemContent::CommandExecution {
            command: "sleep 60".into(),
            input: Vec::new(),
            output: String::new(),
            exit_code: (status == ItemStatus::Completed).then_some(0),
            status,
        },
    };
    let mut timeline = Timeline::default();
    timeline.turns = vec![TurnMeta {
        running: true,
        ..TurnMeta::default()
    }];
    timeline.entries.extend([
        entry("user-0", user_item("run tests")),
        entry(
            "cmd-long",
            EntryContent::Item(command(ItemStatus::InProgress).content),
        ),
        entry(
            "assistant-0",
            assistant("Running tests in the background, waiting."),
        ),
    ]);

    let mut thread = ScriptedThread::new(cx, log_of(&timeline), 0, true);
    cx.update(|cx| cx.set_reduce_motion(true));
    let (_view, cx) = thread.open(cx);
    let cx: &mut VisualTestContext = cx;
    cx.simulate_resize(size(px(720.), px(700.)));
    thread.deliver(cx);
    draw_settled(cx);

    assert!(
        cx.debug_bounds("worklog-running-0-cmd-long").is_some(),
        "collapsed work log with a running command shows its spinner"
    );
    let working_row = cx
        .debug_bounds("working-activity-cmd-long")
        .expect("turn trailer surfaces the hidden running command");
    assert!(
        cx.debug_bounds("activity-row-cmd-long").is_none(),
        "the earlier work log starts collapsed"
    );

    cx.simulate_click(working_row.center(), Modifiers::default());
    draw_settled(cx);
    assert!(
        cx.debug_bounds("activity-row-cmd-long").is_some(),
        "clicking the trailer row expands the folded work log and reveals the command"
    );

    thread.send_window(vec![agent::AgentEvent::ItemCompleted(command(
        ItemStatus::Completed,
    ))]);
    thread.deliver(cx);
    draw_settled(cx);
    assert!(
        cx.debug_bounds("working-activity-cmd-long").is_none(),
        "completing the command clears it from the working trailer"
    );
    assert!(
        cx.debug_bounds("worklog-running-0-cmd-long").is_none(),
        "completing the command clears the folded work log spinner"
    );
}

fn terminal_record(
    action: &str,
    detail: Option<&str>,
    terminal: Option<u64>,
    text: Option<&str>,
) -> agent::AgentEvent {
    agent::AgentEvent::ControlAction(agent::ControlAction {
        actor_thread_id: THREAD.into(),
        actor_title: "Build".into(),
        actor_machine: None,
        action: action.into(),
        detail: detail.map(str::to_owned),
        message_id: None,
        due: None,
        delivery: None,
        terminal,
        text: text.map(str::to_owned),
        command: None,
        cut: None,
    })
}

fn run_record(command: &str) -> agent::AgentEvent {
    let record = terminal_record("terminal_run", None, Some(7), None);
    let agent::AgentEvent::ControlAction(record) = record else {
        unreachable!()
    };
    agent::AgentEvent::ControlAction(agent::ControlAction {
        command: Some(command.into()),
        ..record
    })
}

fn listed_terminal(exit_code: Option<i32>) -> tcode_protocol::TerminalStatus {
    tcode_protocol::TerminalStatus {
        id: 7,
        title: "npm test".into(),
        exited: exit_code.is_some(),
        command: Some("npm test".into()),
        exit_code,
        used_by_model: true,
    }
}

fn owed_terminal() -> tcode_protocol::BackgroundTaskStatus {
    tcode_protocol::BackgroundTaskStatus {
        task: agent::BackgroundTask {
            id: "terminal:7".into(),
            name: "npm test".into(),
            kind: agent::BackgroundKind::Command,
            item_id: None,
            started_at: 1,
            started_reported: true,
        },
        listed: true,
        stopping_since: None,
        ended: false,
        terminal: Some(7),
    }
}

fn control_records(thread: &ScriptedThread, cx: &gpui::VisualTestContext) -> Vec<String> {
    thread.store.read_with(cx, |store, cx| {
        store
            .with_timeline_for(
                Some(THREAD),
                |timeline| {
                    timeline
                        .entries
                        .iter()
                        .filter(|entry| matches!(entry.content, EntryContent::ControlAction(_)))
                        .map(|entry| entry.id.clone())
                        .collect()
                },
                cx,
            )
            .unwrap_or_default()
    })
}

fn drawn(cx: &mut gpui::VisualTestContext, selector: String) -> bool {
    cx.debug_bounds(selector.leak()).is_some()
}

fn replace_status(thread: &ScriptedThread, cx: &mut gpui::VisualTestContext) {
    thread.host.seed_status(thread.status.clone());
    draw_settled(cx);
}

fn open_terminal_thread(
    items: Vec<agent::AgentEvent>,
    terminals: Vec<tcode_protocol::TerminalStatus>,
    owed: Vec<tcode_protocol::BackgroundTaskStatus>,
    cx: &mut TestAppContext,
) -> (
    ScriptedThread,
    gpui::Entity<ChatView>,
    &mut gpui::VisualTestContext,
) {
    let mut thread = ScriptedThread::new(cx, turn_of("turn", items), 0, false);
    let (commands, tabs) = terminals.into_iter().partition(|tab| tab.command.is_some());
    thread.status.terminals = tabs;
    thread.status.command_terminals = commands;
    thread.status.background_tasks = owed;
    thread.host.seed_status(thread.status.clone());
    let (view, cx) = thread.open(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    draw_settled(cx);
    thread.clear_outgoing();
    (thread, view, cx)
}

#[gpui::test]
fn a_run_record_is_drawn_as_a_card_that_follows_its_terminal(cx: &mut TestAppContext) {
    let command = ["npm test"; 20].join("\n");
    let (mut thread, _, cx) = open_terminal_thread(
        vec![run_record(&command)],
        vec![listed_terminal(None)],
        vec![owed_terminal()],
        cx,
    );
    let id = control_records(&thread, cx).remove(0);
    assert!(
        drawn(cx, format!("tool-text-{id}-command-more")),
        "the card holds the recorded command"
    );
    assert!(drawn(cx, format!("terminal-run-running-{id}")));

    thread.status.command_terminals = vec![listed_terminal(Some(3))];
    thread.status.background_tasks.clear();
    replace_status(&thread, cx);
    assert!(drawn(cx, format!("terminal-run-exit-3-{id}")));
    assert!(!drawn(cx, format!("terminal-run-running-{id}")));

    thread.status.command_terminals.clear();
    replace_status(&thread, cx);
    assert!(drawn(cx, format!("terminal-run-gone-{id}")));
}

#[gpui::test]
fn an_interactive_terminals_link_opens_the_panel_on_its_tab(cx: &mut TestAppContext) {
    use crate::window_state::{NavigationPanel, OpenPanel};
    use tcode_protocol::Command;
    let shell = tcode_protocol::TerminalStatus {
        title: "zsh".into(),
        command: None,
        ..listed_terminal(None)
    };
    let (mut thread, view, cx) = open_terminal_thread(
        vec![terminal_record("terminal_open", None, Some(7), None)],
        vec![shell],
        Vec::new(),
        cx,
    );
    let id = control_records(&thread, cx).remove(0);
    let show: &'static str = format!("activity-open-{id}").leak();
    let terminal_commands = |thread: &ScriptedThread| {
        thread
            .commands()
            .into_iter()
            .filter(|command| {
                matches!(
                    command,
                    Command::ToggleTerminalPanel { .. }
                        | Command::CloseTerminalPanel { .. }
                        | Command::ActivateTerminal { .. }
                )
            })
            .collect::<Vec<_>>()
    };
    let activate = Command::ActivateTerminal {
        session_id: THREAD.into(),
        terminal_id: 7,
    };
    let toggle = Command::ToggleTerminalPanel {
        session_id: THREAD.into(),
    };
    click_settled(cx, show);
    assert_eq!(terminal_commands(&thread), [toggle, activate.clone()]);
    click_settled(cx, show);
    assert_eq!(
        terminal_commands(&thread),
        [activate],
        "an open panel stays open"
    );

    let window_state = view.read_with(cx, |chat, _| chat.window_state.clone());
    let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let _heard = cx.update(|_, cx| {
        let opened = opened.clone();
        cx.subscribe(&window_state, move |_, event: &OpenPanel, _| {
            opened.borrow_mut().push(event.0)
        })
    });
    window_state.update(cx, |state, cx| state.set_compact(true, cx));
    draw_settled(cx);
    click_settled(cx, show);
    assert_eq!(*opened.borrow(), [NavigationPanel::Terminal]);

    thread.status.terminals.clear();
    replace_status(&thread, cx);
    assert!(drawn(cx, format!("activity-{id}")));
    assert!(
        cx.debug_bounds(show).is_none(),
        "a closed terminal offers no link"
    );
}

#[gpui::test]
fn show_terminal_on_a_run_card_opens_the_command_beside_the_chat(cx: &mut TestAppContext) {
    let (mut thread, _, cx) = open_terminal_thread(
        vec![run_record("npm test")],
        vec![listed_terminal(Some(0))],
        Vec::new(),
        cx,
    );
    let id = control_records(&thread, cx).remove(0);
    let show: &'static str = format!("terminal-run-show-{id}").leak();
    click_settled(cx, show);
    assert!(drawn(cx, "terminal-window-7".into()));
    assert!(
        thread.store.read_with(cx, |store, _| !store
            .panel_state_for(Some(THREAD))
            .terminal_open),
        "the drawer stays shut"
    );

    thread.status.command_terminals.clear();
    replace_status(&thread, cx);
    assert!(
        !drawn(cx, "terminal-window-7".into()),
        "the window leaves with its terminal"
    );
    assert!(drawn(cx, format!("terminal-run-{id}")));
    assert!(cx.debug_bounds(show).is_none());
}

#[gpui::test]
fn a_typed_record_is_a_line_of_its_own_with_its_text(cx: &mut TestAppContext) {
    let (thread, _, cx) = open_terminal_thread(
        vec![
            terminal_record("terminal_input", Some("7"), Some(7), Some("y\r")),
            terminal_record("terminal_input", Some("7"), Some(7), Some("cd src\rls\r")),
        ],
        vec![listed_terminal(None)],
        Vec::new(),
        cx,
    );
    let ids = control_records(&thread, cx);
    let [short, long] = ids.as_slice() else {
        panic!("two records: {ids:?}");
    };
    for id in [short, long] {
        assert!(drawn(cx, format!("activity-{id}")), "{id} has its line");
        assert!(drawn(cx, format!("activity-detail-{id}")));
    }
    click_settled(cx, format!("activity-{long}").leak());
    click_settled(cx, format!("received-{long}-copy").leak());
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("cd src\\r\nls\\r")
    );
}

#[gpui::test]
fn an_exit_notice_is_not_drawn_raw_and_links_to_its_terminal(cx: &mut TestAppContext) {
    let (mut thread, _, cx) = open_terminal_thread(
        vec![user_event(
            "told",
            "[control] terminal 7 exited with code 3: npm test",
        )],
        vec![listed_terminal(Some(3))],
        Vec::new(),
        cx,
    );
    assert!(drawn(cx, "activity-control-wake-told-0".into()));
    assert!(
        drawn(cx, "activity-detail-control-wake-told-0".into()),
        "the command stands apart from the sentence"
    );
    let link = "activity-open-control-wake-told-0";
    click_settled(cx, link);
    assert!(drawn(cx, "terminal-window-7".into()));

    thread.status.command_terminals.clear();
    replace_status(&thread, cx);
    assert!(drawn(cx, "activity-control-wake-told-0".into()));
    assert!(cx.debug_bounds(link).is_none());
}

#[gpui::test]
fn a_terminal_input_record_from_0_6_draws_as_before(cx: &mut TestAppContext) {
    let (thread, _, cx) = open_terminal_thread(
        vec![
            terminal_record("terminal_input", Some("7"), None, None),
            terminal_record("terminal_input", Some("7"), None, None),
        ],
        vec![listed_terminal(None)],
        Vec::new(),
        cx,
    );
    let ids = control_records(&thread, cx);
    let [first, second] = ids.as_slice() else {
        panic!("two records: {ids:?}");
    };
    assert!(drawn(cx, format!("activity-{first}")));
    assert!(!drawn(cx, format!("activity-{second}")));
    assert!(
        !drawn(cx, format!("activity-detail-{first}")),
        "the id stays hidden"
    );
}

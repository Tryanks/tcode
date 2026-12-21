use super::*;
use crate::chat::tests::*;
use crate::test_frames::draw_settled;
use agent::ItemStatus;
use gpui::TestAppContext;
use tcode_core::session::TurnMeta;

#[gpui::test]
fn steered_notices_render_as_the_hosts_not_bubbles(cx: &mut TestAppContext) {
    use gpui::{VisualTestContext, px, size};
    use tcode_core::session::SteeringStatus;

    let steer = |text: String, status| EntryContent::Steer {
        text,
        status,
        attachments: Vec::new(),
    };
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
            steer(
                "[orchestrate] thread a (\"First\") reported.\nResult (reported via report_result):\none\n\n[orchestrate] thread b (\"Second\") failed.\nthe provider closed".into(),
                SteeringStatus::Pending,
            ),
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
        entry(
            "condition",
            steer(
                format!(
                    "{}w-1 (\"Deploy job\") matched: condition matched (exit code 0) (attempt 1)\nstdout: DONE",
                    tcode_core::condition_watch::CONDITION_WATCH_PREFIX
                ),
                SteeringStatus::Accepted,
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
    assert!(
        cx.debug_bounds("condition-watch-update-condition")
            .is_some(),
        "the condition watch's wake is not its collapsed card"
    );
    assert!(
        cx.debug_bounds("condition-watch-update-body-condition-watch-update-condition")
            .is_none(),
        "the condition watch card should start collapsed"
    );
    for card in [
        "callback-card-orchestrate-callback-results-0",
        "callback-card-orchestrate-callback-results-1",
        "callback-card-orchestrate-callback-request-0",
    ] {
        assert!(cx.debug_bounds(card).is_some(), "{card} is not a card");
    }
    for pending in [
        "callback-card-steering-orchestrate-callback-results-0",
        "callback-card-steering-orchestrate-callback-results-1",
    ] {
        assert!(
            cx.debug_bounds(pending).is_some(),
            "{pending} is not marked"
        );
    }
    assert!(
        cx.debug_bounds("callback-card-steering-orchestrate-callback-request-0")
            .is_none()
    );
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
        "steering-wake",
        "steering-results",
        "steering-request",
        "steering-reminder",
        "steering-watch",
    ] {
        assert!(cx.debug_bounds(bubble).is_none(), "{bubble} is a bubble");
    }
    for message in ["incoming-reminder", "incoming-watch"] {
        assert!(
            cx.debug_bounds(message).is_some(),
            "{message} is not a message"
        );
    }
    assert!(
        cx.debug_bounds("incoming-open-watch-0").is_some(),
        "the message does not name its thread"
    );
    assert!(
        cx.debug_bounds("incoming-steering-watch").is_some(),
        "the pending message is not marked"
    );

    let body = "callback-card-body-orchestrate-callback-request-0";
    assert!(cx.debug_bounds(body).is_none());
    let toggle = cx
        .debug_bounds("callback-card-toggle-orchestrate-callback-request-0")
        .expect("a request offers its whole text");
    cx.simulate_click(toggle.center(), gpui::Modifiers::default());
    draw_settled(cx);
    assert!(
        cx.debug_bounds(body).is_some(),
        "the request is not shown whole"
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

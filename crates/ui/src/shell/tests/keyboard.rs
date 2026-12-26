use super::*;

#[gpui::test]
fn navigation_dismisses_mobile_keyboards_but_preserves_explicit_editing_focus(
    cx: &mut TestAppContext,
) {
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    as_mobile(cx);
    resize(cx, 393.);
    let store = store_of(&shell, cx);
    let tap_composer = |cx: &mut VisualTestContext| {
        settle(cx);
        click("composer-card", cx);
    };
    let show = |id: &str, cx: &mut VisualTestContext| {
        store.update(cx, |s, cx| s.show_thread(id.into(), cx));
        serve_thread(&host, id);
        await_loaded(&shell, id, cx);
        draw(cx);
    };
    let unraised = Vec::<String>::new();
    for width in [1024., 393.] {
        resize(cx, width);
        for id in ["thread-1", "thread-2"] {
            if id == "thread-2" {
                tap_composer(cx);
            }
            show(id, cx);
            assert_eq!(typed_reaches(&host, cx), unraised, "showing {id}");
        }
        if shell.read_with(cx, |s, cx| s.compact(cx)) {
            tap_composer(cx);
            cx.update(|w, cx| shell.update(cx, |s, cx| assert!(s.back(w, cx))));
            draw(cx);
            show("thread-2", cx);
            assert_eq!(typed_reaches(&host, cx), unraised, "back and in again");
        }
        for destination in [
            Destination::Panel,
            Destination::Hosts,
            Destination::Settings,
        ] {
            tap_composer(cx);
            shell.update(cx, |s, cx| s.go(destination, cx));
            draw(cx);
            show("thread-2", cx);
            assert_eq!(
                typed_reaches(&host, cx),
                unraised,
                "{destination:?} and back"
            );
        }
    }
    tap_composer(cx);
    for width in [1024., 393.] {
        resize(cx, width);
        draw(cx);
        assert_eq!(typed_reaches(&host, cx), ["thread-2"], "at {width}");
    }
}

#[gpui::test]
fn keyboard_cover_changes_keep_editor_focus_until_explicit_dismissal(cx: &mut TestAppContext) {
    let _g = locale();
    cx.update(crate::test_client::init);
    as_mobile(cx);
    let (shell, host, _, cx) =
        mount_restored_at_width(cx, &["hosts", "threads", "thread"], true, 393., "plan");
    restore_index(&shell, &host, true, cx);
    restore_status(&shell, &host, cx);
    host.send([
        ev_settings(Default::default()),
        ev_snap("thread-a", 0, Vec::new()),
    ]);
    await_loaded(&shell, "thread-a", cx);
    settle(cx);
    click("composer-card", cx);
    crate::test_frames::occlude(
        cx,
        gpui::Edges {
            bottom: px(400.),
            ..Default::default()
        },
    );
    draw(cx);
    crate::test_frames::occlude(cx, gpui::Edges::default());
    draw(cx);
    cx.simulate_input("keyboard draft");
    let card = bounds("composer-card", cx);
    tap(gpui::point(card.center().x, card.top() - px(40.)), cx);
    cx.simulate_input(" and more");
    let _ = sent(&host);
    tap(card.center(), cx);
    keys("enter", cx);
    draw(cx);
    assert_eq!(
        turns_sent(&host),
        [("thread-a".to_owned(), "keyboard draft".to_owned())],
        "a tap on the composer resumes editing"
    );
}

#[gpui::test]
fn a_subagent_thread_composer_is_its_settings_read_only(cx: &mut TestAppContext) {
    let _g = locale();
    cx.update(crate::test_client::init);
    let (shell, host, _, cx) =
        mount_restored_at_width(cx, &["hosts", "threads", "thread"], true, 1200., "plan");
    restore_index(&shell, &host, true, cx);
    restore_status(&shell, &host, cx);
    let show = |cx: &mut VisualTestContext| {
        shell.update(cx, |s, cx| s.go(Destination::Thread, cx));
        settle(cx);
    };
    let tap_field = |cx: &mut VisualTestContext| {
        let card = bounds("composer-card", cx);
        tap(gpui::point(card.center().x, card.top() + px(24.)), cx);
    };
    deliver_thread(&shell, &host, "thread-a", false, cx);
    settle(cx);
    tap_field(cx);
    assert_eq!(
        typed_reaches(&host, cx),
        ["thread-a"],
        "the lead's field types"
    );
    deliver_thread(&shell, &host, "child", true, cx);
    settle(cx);
    sent(&host);
    assert_eq!(
        keyboard_pane(&shell, cx),
        Some(0),
        "the keyboard stays in the pane"
    );
    keys("x y enter", cx);
    draw(cx);
    assert!(
        sent(&host)
            .iter()
            .all(|p| !matches!(p, ClientPayload::Command(_))),
        "a key on a subagent's thread sent a command"
    );
    deliver_thread(&shell, &host, "thread-a", false, cx);
    settle(cx);
    assert_eq!(
        typed_reaches(&host, cx),
        ["thread-a"],
        "the field has it back, with nothing typed on the subagent's thread"
    );
    cx.simulate_input("parent draft");
    draw(cx);
    as_mobile(cx);
    for width in [1200., 393.] {
        deliver_thread(&shell, &host, "thread-a", false, cx);
        resize(cx, width);
        show(cx);
        assert!(bound("composer-card", cx));

        deliver_thread(&shell, &host, "child", true, cx);
        show(cx);
        sent(&host);
        for absent in [
            "composer-card",
            "composer-settings-drawer",
            "send-message",
            "stop-turn",
            "steer-turn",
            "attach-menu",
            "overflow-controls",
        ] {
            assert!(!bound(absent, cx), "{absent} is drawn at {width}");
        }
        let row = bounds("composer-subagent", cx);
        for selector in [
            "model-picker",
            "traits-chip",
            "context-meter",
            "permission-chip",
        ] {
            click(selector, cx);
            for pane in ["permission-pane", "context-pane"] {
                assert!(!bound(pane, cx), "{selector} opened {pane} at {width}");
            }
        }
        cx.simulate_click(row.center(), Default::default());
        keys("x shift-tab enter", cx);
        draw(cx);
        assert!(
            sent(&host)
                .iter()
                .all(|p| !matches!(p, ClientPayload::Command(_))),
            "a subagent's composer must not send commands"
        );
    }
    deliver_thread(&shell, &host, "thread-a", false, cx);
    resize(cx, 1200.);
    tap_field(cx);
    keys("end x enter", cx);
    draw(cx);
    assert_eq!(
        turns_sent(&host),
        [("thread-a".to_owned(), "parent draftx".to_owned())],
        "the lead's draft is intact"
    );
}

#[gpui::test]
fn software_keyboard_restored_terminal_does_not_raise_keyboard(cx: &mut TestAppContext) {
    let _g = locale();
    as_mobile(cx);
    let (shell, host, _, cx) = mount_restored_at_width(
        cx,
        &["hosts", "threads", "thread", "panel"],
        true,
        1024.,
        "terminal",
    );
    restore_index(&shell, &host, true, cx);
    let mut status = session_status("thread-a", std::path::Path::new("/project"));
    status.terminal_open = true;
    host.send([ev_status(status)]);
    await_restore_update(&shell, cx, |s, cx| {
        s.chat_active_session_for(Some("thread-a"), cx).is_some()
    });
    host.send([
        ev_settings(Default::default()),
        ev_snap("thread-a", 0, Vec::new()),
    ]);
    await_loaded(&shell, "thread-a", cx);
    assert!(
        store_of(&shell, cx)
            .read_with(cx, |s, _| s.panel_state_for(Some("thread-a")).terminal_open)
    );
    settle(cx);
    cx.update(|w, cx| {
        assert!(
            w.focused(cx).is_none(),
            "a restored terminal must not steal focus after navigation has blurred"
        )
    });
}

#[gpui::test]
fn timeline_selection_copies_without_focusing_the_composer(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount(cx);
    cx.update(|w, _| w.activate_window());
    let session = "thread-1";
    let cwd = std::path::Path::new("/tmp/tcode-selection");
    let records = vec![
        turn_start("turn-1"),
        msg_done("answer", "Selectable answer alpha beta gamma"),
        turn_done("turn-1"),
    ];
    let meta = meta_for(
        agent::ProviderKind::ClaudeCode,
        &cwd.to_string_lossy(),
        None,
        session,
        0,
    );
    host.send([
        ev_settings(Default::default()),
        ev_index(vec![meta], Vec::new()),
        ev_status(session_status(session, cwd)),
        ev_snap(session, 0, records),
    ]);
    store_of(&shell, cx).update(cx, |s, cx| s.show_thread(session.into(), cx));
    await_loaded(&shell, session, cx);
    resize(cx, 1200.);
    let text = bounds("markdown-block-0", cx);
    let at = |dx: f32| gpui::point(text.left() + px(dx), text.center().y);
    let none = gpui::Modifiers::default();
    let select =
        |from: gpui::Point<Pixels>, to: gpui::Point<Pixels>, cx: &mut VisualTestContext| {
            cx.simulate_mouse_down(from, MouseButton::Left, none);
            draw(cx);
            for step in [from + gpui::point(px(5.), px(0.)), to] {
                cx.simulate_mouse_move(step, Some(MouseButton::Left), none);
                draw(cx);
            }
            cx.simulate_mouse_up(to, MouseButton::Left, none);
            draw(cx);
            keys("secondary-c", cx);
            draw(cx);
            cx.read_from_clipboard().and_then(|i| i.text())
        };

    assert_eq!(
        select(at(1.), at(600.), cx).as_deref(),
        Some("Selectable answer alpha beta gamma")
    );
    assert_eq!(typed_reaches(&host, cx), Vec::<String>::new(), "selecting");

    cx.simulate_mouse_down(at(30.), MouseButton::Left, none);
    cx.simulate_mouse_up(at(30.), MouseButton::Left, none);
    draw(cx);
    assert_eq!(typed_reaches(&host, cx), Vec::<String>::new(), "a press");
    click("composer-card", cx);
    assert_eq!(
        typed_reaches(&host, cx),
        [session],
        "a press on the composer"
    );
}

#[gpui::test]
fn a_passage_selected_in_the_transcript_stays_selected_when_a_recording_is_discarded(
    cx: &mut TestAppContext,
) {
    let _g = locale();
    reduce_motion(cx);
    let recorder = Rc::new(crate::test_client::Recorder::default());
    let client = TestHost {
        speech: Some(Rc::new(crate::test_client::Recognizer::default())),
        recorder: Some(recorder.clone()),
        ..Default::default()
    };
    let (shell, host, cx) = mount_with(cx, Some(Rc::new(client)));
    cx.update(|w, cx| {
        w.activate_window();
        crate::device::DevicePreferences::set_send_recordings(true, cx);
    });
    let session = "thread-1";
    let cwd = std::path::Path::new("/tmp/tcode-take-selection");
    let records = vec![
        turn_start("turn-1"),
        msg_done("answer", "Selectable answer alpha beta gamma"),
        turn_done("turn-1"),
    ];
    let provider = agent::ProviderKind::ClaudeCode;
    let meta = meta_for(provider, &cwd.to_string_lossy(), None, session, 0);
    let hears = agent::ModelSpec {
        id: "hears".into(),
        display_name: "hears".into(),
        is_default: false,
        options: Vec::new(),
        hears: true,
    };
    let providers = tcode_protocol::ProvidersStatus {
        model_catalogs: [(provider, vec![hears])].into(),
        ..Default::default()
    };
    let mut status = session_status(session, cwd);
    status.requested_model = Some("hears".into());
    host.send([
        ev_settings(Default::default()),
        (
            Topic::Providers,
            ServerEvent::ProvidersReplaced(Box::new(providers)),
        ),
        ev_index(vec![meta], Vec::new()),
        ev_status(status),
        ev_snap(session, 0, records),
    ]);
    store_of(&shell, cx).update(cx, |s, cx| s.show_thread(session.into(), cx));
    await_loaded(&shell, session, cx);
    resize(cx, 1200.);
    let text = bounds("markdown-block-0", cx);
    let at = |dx: f32| gpui::point(text.left() + px(dx), text.center().y);
    let none = gpui::Modifiers::default();
    cx.simulate_mouse_down(at(1.), MouseButton::Left, none);
    draw(cx);
    for step in [at(6.), at(120.)] {
        cx.simulate_mouse_move(step, Some(MouseButton::Left), none);
        draw(cx);
    }
    cx.simulate_mouse_up(at(120.), MouseButton::Left, none);
    settle(cx);
    assert!(
        bound("edit-menu-quote", cx),
        "the selected passage has its bar over it"
    );

    click("voice-mic", cx);
    let heard = recorder.events.borrow().clone().expect("a recording");
    heard
        .try_send(tcode_client::speech::SpeechEvent::Ready)
        .unwrap();
    settle(cx);
    assert!(
        bound("voice-discard", cx),
        "the recording stands where the field was"
    );
    keys("escape", cx);
    settle(cx);
    assert!(!bound("voice-discard", cx), "Escape discards the recording");
    assert!(
        bound("edit-menu-quote", cx),
        "discarding the recording deselected the passage"
    );
}

#[gpui::test]
fn a_drag_in_the_transcript_selects_under_the_pointer_while_a_reply_streams(
    cx: &mut TestAppContext,
) {
    let _g = locale();
    let (shell, host, cx) = mount(cx);
    cx.update(|w, cx| {
        w.activate_window();
        cx.set_reduce_motion(true);
    });
    let session = "thread-1";
    let cwd = std::path::Path::new("/tmp/tcode-selection");
    let streamed = |id: &str, text: String| agent::AgentEvent::Delta {
        item_id: id.into(),
        kind: agent::DeltaKind::AssistantText,
        text,
    };
    let records = vec![
        turn_start("turn-1"),
        msg_done(
            "finished",
            &format!(
                "Done.\n\nselectable {}",
                "words of the finished answer ".repeat(12)
            ),
        ),
        turn_done("turn-1"),
        turn_start("turn-2"),
        streamed("streaming", "The next answer arrives. ".repeat(20)),
    ];
    let meta = meta_for(
        agent::ProviderKind::ClaudeCode,
        &cwd.to_string_lossy(),
        None,
        session,
        0,
    );
    let mut status = session_status(session, cwd);
    status.activity.working = true;
    status.activity.turn_running = true;
    status.running_turn = Some(tcode_core::session::RunningTurn {
        turn: 1,
        started_at: Some(cx.update(|_, cx| crate::time::now_millis(cx))),
    });
    host.send([
        ev_settings(Default::default()),
        ev_index(vec![meta], Vec::new()),
        ev_status(status),
        ev_snap(session, 2, records),
    ]);
    store_of(&shell, cx).update(cx, |s, cx| s.show_thread(session.into(), cx));
    await_loaded(&shell, session, cx);
    cx.simulate_resize(size(px(1200.), px(680.)));
    draw(cx);
    let text = bounds("markdown-block-1", cx);
    let line = text.top() + px(8.);
    let none = gpui::Modifiers::default();
    let (from, to) = (
        gpui::point(text.left() + px(2.), line),
        gpui::point(text.left() + px(70.), line),
    );
    let copy = |cx: &mut VisualTestContext| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
        keys(
            if cfg!(target_os = "macos") {
                "cmd-c"
            } else {
                "ctrl-c"
            },
            cx,
        );
        draw(cx);
        cx.read_from_clipboard()
            .and_then(|i| i.text())
            .filter(|t| !t.is_empty())
    };
    cx.simulate_mouse_down(from, MouseButton::Left, none);
    draw(cx);
    cx.simulate_mouse_move(to, Some(MouseButton::Left), none);
    draw(cx);
    cx.simulate_mouse_up(to, MouseButton::Left, none);
    draw(cx);
    let still = copy(cx);
    assert!(still.as_deref().is_some_and(|t| t.starts_with("sel")));

    cx.simulate_mouse_down(from, MouseButton::Left, none);
    draw(cx);
    for step in 1..=8 {
        host.send([ev_agent(
            session,
            streamed(
                "streaming",
                format!("arrived {step} {}", "and more ".repeat(12)),
            ),
        )]);
        cx.run_until_parked();
        cx.run_until_parked();
        cx.simulate_mouse_move(
            from + (to - from) * (step as f32 / 8.),
            Some(MouseButton::Left),
            none,
        );
        draw(cx);
    }
    cx.simulate_mouse_up(to, MouseButton::Left, none);
    draw(cx);
    assert_eq!(copy(cx), still);
}

#[gpui::test]
fn a_focused_control_keeps_the_keyboard_through_a_zoom_and_a_compact_flip(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    reduce_motion(cx);
    serve_running_command(&host);
    settle(cx);
    click("activity-row-cmd", cx);
    keys("secondary-d", cx);
    settle(cx);
    keys("secondary-alt-left", cx);
    settle(cx);
    let _ = sent(&host);
    cx.update(|w, cx| w.focus_prev(cx));
    keys("shift", cx);
    settle(cx);
    let focused = cx
        .update(|w, cx| w.focused(cx))
        .expect("the header holds the keyboard");
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    let still = |what: &str, cx: &mut VisualTestContext| {
        assert_eq!(
            cx.update(|w, cx| w.focused(cx)).as_ref(),
            Some(&focused),
            "{what}: the header lost the keyboard"
        );
    };

    keys("secondary-shift-enter", cx);
    settle(cx);
    assert!(bound("zoomed-pane", cx));
    still("zoomed", cx);
    keys("secondary-shift-enter", cx);
    settle(cx);
    assert!(!bound("zoomed-pane", cx));
    still("back in its slot", cx);

    as_mobile(cx);
    cx.simulate_resize(size(px(899.), px(800.)));
    settle(cx);
    shell.read_with(cx, |s, cx| assert!(s.compact(cx)));
    still("compact", cx);
}

#[gpui::test]
fn a_question_answer_field_stays_above_the_keyboard(cx: &mut TestAppContext) {
    let _g = locale();
    let (_shell, host, cx) = mount_panes(cx);
    as_mobile(cx);
    reduce_motion(cx);
    cx.simulate_resize(size(px(393.), px(852.)));
    let mut status = session_status("thread-1", std::path::Path::new(PANES_CWD));
    status.activity.working = true;
    status.activity.turn_running = true;
    status.running_turn = Some(tcode_core::session::RunningTurn {
        turn: 0,
        started_at: None,
    });
    status.pending_user_input = Some(tcode_core::session::PendingUserInput {
        request_id: "ask".into(),
        parent_item_id: None,
        questions: vec![agent::UserInputQuestion {
            id: "storage".into(),
            header: "Storage".into(),
            question: "Which storage should the migration use?".into(),
            options: (0..4)
                .map(|n| agent::UserInputOption {
                    label: format!("Option {n}"),
                    description: "What choosing this one would mean for the migration.".into(),
                })
                .collect(),
            multi_select: false,
            prefill: None,
            optional: false,
        }],
        delivery: agent::UserInputDelivery::Blocking,
    });
    serve_log(&host, status, vec![turn_start("turn")]);
    settle(cx);
    let field = bounds("ui-custom-answer", cx);
    tap(field.center(), cx);
    crate::test_frames::occlude(
        cx,
        gpui::Edges {
            top: px(59.),
            bottom: px(336.),
            ..Default::default()
        },
    );
    settle(cx);
    let shown = cx.update(|w, _| w.fully_visible_bounds());
    let (panels, field, card) = (
        bounds("composer-panels", cx),
        bounds("ui-custom-answer", cx),
        bounds("composer-card", cx),
    );
    assert!(
        panels.top() >= shown.top() && card.bottom() <= shown.bottom(),
        "the composer is drawn in what the keyboard leaves: {panels:?} and {card:?} in {shown:?}"
    );
    assert!(
        field.top() >= panels.top() && field.bottom() <= panels.bottom(),
        "the answer field is in view in its panels: {field:?} in {panels:?}"
    );
    cx.simulate_input("one\ntwo\nthree");
    settle(cx);
    let (grown, panels) = (
        bounds("ui-custom-answer", cx),
        bounds("composer-panels", cx),
    );
    assert!(
        grown.size.height > field.size.height,
        "the field shows every line of the answer: {grown:?} after {field:?}"
    );
    assert!(
        grown.top() >= panels.top() && grown.bottom() <= panels.bottom(),
        "the grown field is still in view in its panels: {grown:?} in {panels:?}"
    );
}

#[gpui::test]
fn the_first_tap_after_a_flick_over_the_composer_sends(cx: &mut TestAppContext) {
    use gpui::TouchPhase::{Ended, Moved, Started};
    let _g = locale();
    cx.update(crate::test_client::init);
    as_mobile(cx);
    let (shell, host, _, cx) =
        mount_restored_at_width(cx, &["hosts", "threads", "thread"], true, 393., "plan");
    restore_index(&shell, &host, true, cx);
    restore_status(&shell, &host, cx);
    host.send([
        ev_settings(Default::default()),
        ev_snap("thread-a", 0, Vec::new()),
    ]);
    await_loaded(&shell, "thread-a", cx);
    settle(cx);
    click("composer-card", cx);
    cx.simulate_input("ship it");
    settle(cx);
    let _ = sent(&host);
    let card = bounds("composer-card", cx);
    let (x, y) = (card.center().x.as_f32(), card.top().as_f32() + 24.);
    touch_drag(
        cx,
        1,
        &[
            (Started, x, y, 0),
            (Moved, x, y + 20., 16),
            (Moved, x, y + 40., 16),
            (Moved, x, y + 60., 16),
            (Ended, x, y + 60., 0),
        ],
    );
    cx.update(|window, cx| window.simulate_next_frame(cx));
    draw(cx);
    let send = bounds("send-message", cx).center();
    crate::test_frames::tap(cx, 2, send);
    assert_eq!(
        turns_sent(&host),
        [("thread-a".to_owned(), "ship it".to_owned())]
    );
}

fn phone_with_an_effort_sheet<'a>(
    turn_running: bool,
    draft: &str,
    fast_mode: bool,
    cx: &'a mut TestAppContext,
) -> (MountedShell, &'a mut VisualTestContext) {
    cx.update(crate::test_client::init);
    as_mobile(cx);
    let (shell, host, _, cx) =
        mount_restored_at_width(cx, &["hosts", "threads", "thread"], true, 393., "plan");
    restore_index(&shell, &host, true, cx);
    let mut status = session_status("thread-a", std::path::Path::new("/project"));
    status.steering_supported = true;
    status.activity.turn_running = turn_running;
    status.options_pending_restart = turn_running;
    status.provider_option_descriptors = vec![agent::OptionDescriptor::Select {
        id: "effort".into(),
        label: "Effort".into(),
        options: ["low", "high"]
            .map(|level| agent::SelectOption::new(level, level))
            .to_vec(),
        default_value: None,
        role: agent::OptionRole::Effort,
        apply: Default::default(),
        recommended: None,
        permissive: None,
        minimum: None,
    }];
    if fast_mode {
        status
            .provider_option_descriptors
            .push(agent::OptionDescriptor::Boolean {
                id: "fast".into(),
                label: "Fast".into(),
                default_value: false,
                role: agent::OptionRole::Speed,
                apply: Default::default(),
                recommended: None,
                permissive: None,
            });
    }
    status.provider_option_selections = vec![agent::OptionSelection {
        id: "effort".into(),
        value: "high".into(),
    }];
    host.send([
        ev_status(status),
        ev_settings(Default::default()),
        ev_snap("thread-a", 0, Vec::new()),
    ]);
    await_loaded(&shell, "thread-a", cx);
    settle(cx);
    click("composer-card", cx);
    cx.simulate_input(draft);
    settle(cx);
    let chip = bounds("traits-chip", cx).center();
    crate::test_frames::tap(cx, 1, chip);
    settle(cx);
    let _ = sent(&host);
    (host, cx)
}

fn commands_after_tapping_fast_mode(
    host: &MountedShell,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    let bolt = bounds("traits-fast-mode", cx).center();
    crate::test_frames::tap(cx, 2, bolt);
    sent(host)
        .into_iter()
        .filter_map(|payload| match payload {
            ClientPayload::Command(Command::SetActiveOption { id, value, .. }) => {
                Some(format!("{id}={}", value.unwrap_or_default()))
            }
            ClientPayload::Command(Command::SendTurn { text, .. }) => Some(format!("send {text}")),
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn a_tap_on_a_sheet_over_the_queue_button_is_the_sheets(cx: &mut TestAppContext) {
    let _g = locale();
    let (host, cx) = phone_with_an_effort_sheet(true, "not yet", true, cx);
    let (bolt, queue) = (bounds("traits-fast-mode", cx), bounds("steer-turn", cx));
    assert!(
        queue.contains(&bolt.center()),
        "the sheet's button lies over the composer's: {bolt:?} over {queue:?}"
    );
    assert_eq!(commands_after_tapping_fast_mode(&host, cx), ["fast=true"]);
}

#[gpui::test]
fn the_first_tap_after_a_flick_over_a_sheet_reaches_its_button(cx: &mut TestAppContext) {
    use gpui::TouchPhase::{Ended, Moved, Started};
    let _g = locale();
    let (host, cx) = phone_with_an_effort_sheet(false, "", true, cx);
    let sheet = bounds("touch-picker-sheet", cx);
    let (x, top) = (sheet.center().x.as_f32(), sheet.top().as_f32());
    for (y, dx, dy) in [
        (top + 30., 0., 20.),
        (top + 30., -20., 0.),
        (top - 200., 0., 20.),
    ] {
        touch_drag(
            cx,
            1,
            &[
                (Started, x, y, 0),
                (Moved, x + dx, y + dy, 16),
                (Moved, x + dx * 2., y + dy * 2., 16),
                (Moved, x + dx * 3., y + dy * 3., 16),
                (Ended, x + dx * 3., y + dy * 3., 0),
            ],
        );
        cx.update(|window, cx| window.simulate_next_frame(cx));
        draw(cx);
        assert_eq!(commands_after_tapping_fast_mode(&host, cx), ["fast=true"]);
    }
}

#[gpui::test]
fn tapping_fast_mode_on_a_model_without_it_says_why_and_then_goes(cx: &mut TestAppContext) {
    let _g = locale();
    let (host, cx) = phone_with_an_effort_sheet(false, "", false, cx);
    let sheet = bounds("touch-picker-sheet", cx);
    let bolt = bounds("traits-fast-mode", cx).center();
    let said = |cx: &mut VisualTestContext| cx.debug_bounds("tooltip-surface").is_some();

    assert!(commands_after_tapping_fast_mode(&host, cx).is_empty());
    settle(cx);
    assert!(said(cx));
    assert_eq!(bounds("touch-picker-sheet", cx), sheet);
    cx.executor().advance_clock(Duration::from_secs(4));
    settle(cx);
    assert!(!said(cx));

    crate::test_frames::tap(cx, 3, bolt);
    settle(cx);
    assert!(said(cx));
    crate::test_frames::touch(cx, 4, gpui::TouchPhase::Started, sheet.origin);
    settle(cx);
    assert!(!said(cx));
}

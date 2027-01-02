use super::*;

#[test]
fn dropping_threads_into_a_composer_preserves_the_draft_and_edits_inline() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    for draft in [false, true] {
        let (shell, host, cx) = mount_panes(cx);
        serve_mention_composer(&host, "thread-1", draft);
        let mut pinned = codex_meta(PANES_CWD, "pinned", 3);
        pinned.pinned_at = Some(3);
        pinned.title = "发布 [计划]".into();
        let mut other = codex_meta(PANES_CWD, "thread-2", 1);
        other.settled_at = draft.then_some(1);
        other.project_id = Some("sample".into());
        let (index, outside) = crate::test_client::host_index(
            vec![codex_meta(PANES_CWD, "thread-1", 2), other, pinned],
            vec![project("sample", "Sample", PANES_CWD, 1)],
            Default::default(),
        );
        host.send1(Topic::Index, ServerEvent::IndexSnapshot(index));
        settle(cx);
        assert_eq!(bound("new-thread-title", cx), draft);
        if draft {
            click_settle("settled-recent", cx);
            let query = std::iter::from_fn(|| host.outgoing.try_recv().ok())
                .map(|line| decode_client_line(&line).unwrap())
                .find(|msg| {
                    matches!(
                        msg.payload,
                        ClientPayload::Query(tcode_protocol::Query::SettledSessions { .. })
                    )
                })
                .expect("the settled shelf requests its page");
            answer_query(
                &host,
                query.id,
                Ok(tcode_protocol::QueryResponse::SettledSessions(
                    tcode_protocol::SessionPage {
                        sessions: outside,
                        ..Default::default()
                    },
                )),
            );
            settle(cx);
        }
        click("composer-card", cx);
        cx.type_text("see after");
        settle(cx);
        let card = bounds("composer-card", cx);
        let start = fuju::Point::new(card.x + 16., card.y + 24.);
        drag_row("sidebar-thread-thread-2", start, cx);
        assert!(bound("drag-ghost-thread-thread-2", cx));
        assert!(!bound("pane-drop-indicator", cx));
        cx.release(start, PointerButton::Primary, Default::default());
        settle(cx);
        assert!(card.contains(bounds("composer-mention", cx).center()));
        keys("backspace backspace", cx);
        settle(cx);
        assert!(!bound("composer-mention", cx));
        keys("right right right right", cx);
        let foot = fuju::Point::new(card.center().x, card.bottom() - 2.);
        let pinned = bounds("sidebar-thread-pinned", cx).center();
        cx.press(pinned, PointerButton::Primary, Default::default());
        draw(cx);
        cx.move_to(pinned + fuju::Point::new(20., 0.), Default::default());
        draw(cx);
        assert!(bound("drag-ghost-thread-pinned", cx));
        assert!(
            !bound("pane-drop-indicator", cx),
            "the last drop cleared the dock preview"
        );
        cx.move_to(foot, Default::default());
        settle(cx);
        assert!(!bound("pane-drop-indicator", cx));
        cx.release(foot, PointerButton::Primary, Default::default());
        settle(cx);
        assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
        assert!(!sent(&host).iter().any(|payload| matches!(
            payload,
            ClientPayload::Command(
                Command::SendTurn { .. }
                    | Command::PinSession { .. }
                    | Command::UnpinSession { .. }
                    | Command::ReorderPinned { .. }
                    | Command::SettleSession { .. }
                    | Command::UnsettleSession { .. }
            )
        )));
        cx.type_text("more ");
        settle(cx);
        click_settle("composer-mention", cx);
        assert!(bound("tcode-popup-menu", cx));
        keys("escape", cx);
        settle(cx);
        click("send-message", cx);
        assert_eq!(
            turns_sent(&host),
            [(
                "thread-1".into(),
                r"see [@发布 \[计划\]](tcode-thread://pinned) more after".into()
            )]
        );
    }
}

#[test]
fn a_thread_dropped_on_an_agents_composer_is_mentioned_to_the_agent() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    for width in [2000., 1000.] {
        let (shell, host, cx) = mount_lead_with_agent(cx);
        serve_mention_composer(&host, "thread-1", false);
        let store = store_of(&shell, cx);
        let lead = store.read_with(cx, |s, cx| {
            crate::shell::side_host_for(&s.thread_key("thread-1"), cx)
        });
        open_agent_in(&store, "agent-1", lead, cx);
        serve_thread(&host, "agent-1");
        serve_mention_composer(&host, "agent-1", false);
        resize(cx, width);
        settle(cx);
        let agent = bounds("chat-side-header", cx).center().x;
        let to = fuju::Point::new(agent, bounds("composer-card", cx).center().y);
        drag_row("sidebar-thread-thread-2", to, cx);
        assert!(!bound("pane-drop-indicator", cx));
        cx.release(to, PointerButton::Primary, Default::default());
        settle(cx);
        assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
        keys("enter", cx);
        assert_eq!(
            turns_sent(&host),
            [(
                "agent-1".into(),
                "[@thread-2](tcode-thread://thread-2)".into()
            )]
        );
    }
}

#[test]
fn a_zoomed_composer_accepts_thread_mentions() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    serve_mention_composer(&host, "thread-1", false);
    choose_from_palette(&shell, &PaneLayout::Columns.label(), cx);
    settle(cx);
    keys("secondary-shift-enter", cx);
    settle(cx);
    assert!(bound("zoomed-pane", cx));
    let to = bounds("composer-card", cx).center();
    drag_row("sidebar-thread-thread-2", to, cx);
    cx.release(to, PointerButton::Primary, Default::default());
    settle(cx);
    assert!(bound("composer-mention", cx));
    assert!(bound("zoomed-pane", cx));
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into()), None]);
}

#[test]
fn a_thread_dropped_on_a_pane_opens_beside_or_replaces_it() {
    let cx = &mut crate::test_frames::Driver::new();
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    for beside in [true, false] {
        let (shell, host, cx) = mount_panes(cx);
        let pane = only_pane(&shell, cx);
        let to = if beside {
            fuju::Point::new(pane.right() - 40., pane.center().y)
        } else {
            pane.center()
        };
        serve_mention_composer(&host, "thread-1", false);
        settle(cx);
        let card = bounds("composer-card", cx);
        drag_row("sidebar-thread-thread-2", card.center(), cx);
        assert!(!bound("pane-drop-indicator", cx));
        cx.move_to(to, Default::default());
        settle(cx);
        assert!(bound("pane-drop-indicator", cx));

        cx.release(to, PointerButton::Primary, fuju::Modifiers::default());
        draw(cx);
        serve_thread(&host, "thread-2");
        await_restore_update(&shell, cx, |store, cx| {
            !store.chat_loading_for(Some("thread-2"), cx)
        });
        crate::test_frames::draw_settled(cx);
        if beside {
            assert_eq!(
                pane_threads(&shell, cx),
                [Some("thread-1".into()), Some("thread-2".into())]
            );
            assert_eq!(keyboard_pane(&shell, cx), Some(1));
        } else {
            assert_eq!(pane_threads(&shell, cx), [Some("thread-2".into())]);
        }
        store_of(&shell, cx).read_with(cx, |store, _| {
            assert!(store.is_thread_open("thread-2"));
            assert_eq!(store.is_thread_open("thread-1"), beside);
        });
    }
}

#[test]
fn a_subagent_card_opens_its_thread_beside_its_lead() {
    let cx = &mut crate::test_frames::Driver::new();
    let _locale_guard = locale();
    let (shell, host, cx) = mount_panes(cx);
    cx.keys("secondary-2");
    serve_and_load(&shell, &host, "thread-2", cx);
    let (topic, ServerEvent::IndexSnapshot(mut index)) = panes_index(&[]) else {
        unreachable!("panes_index sends a snapshot");
    };
    let mut mirror = index.sessions[1].clone();
    mirror.id = "mirror".into();
    mirror.title = "mirror".into();
    mirror.parent_session_id = Some("thread-1".into());
    mirror.native_subagent = Some("spawn-1".into());
    index.sessions.push(mirror);
    host.send1(topic, ServerEvent::IndexSnapshot(index));
    cx.keys("secondary-1");
    serve_spawning(&host, "thread-1", &["spawn-1"]);
    await_restore_update(&shell, cx, |store, cx| {
        store.thread_meta("mirror").is_some() && !store.chat_loading_for(Some("thread-1"), cx)
    });
    settle(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
    click("thread-card-spawn-1", cx);
    serve_thread(&host, "mirror");
    let mut status = session_status("mirror", std::path::Path::new(PANES_CWD));
    status.conversation_read_only = true;
    host.send([ev_status(status)]);
    await_restore_update(&shell, cx, |store, cx| {
        !store.chat_loading_for(Some("mirror"), cx)
            && store.native_subagent_readonly_for(Some("mirror"), cx)
    });
    settle(cx);
    let store = store_of(&shell, cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
    assert!(bound("chat-side-header", cx));
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    store.read_with(cx, |store, _| {
        assert!(store.is_thread_open("thread-1"));
        assert!(store.is_thread_open("mirror"));
    });
    assert!(bound("composer-subagent", cx));
    sent(&host);
    cx.keys("x enter");
    draw(cx);
    assert!(
        sent(&host)
            .iter()
            .all(|payload| !matches!(payload, ClientPayload::Command(_)))
    );

    keys("escape", cx);
    settle(cx);
    assert!(!bound("chat-side-header", cx));
    assert_eq!(
        typed_reaches(&host, cx),
        ["thread-1"],
        "the keyboard is back in the lead's composer"
    );
    store.read_with(cx, |s, _| assert!(!s.is_thread_open("mirror")));

    for press in 0..2 {
        click_settle("thread-card-spawn-1", cx);
        assert_eq!(
            pane_threads(&shell, cx),
            [Some("thread-1".into())],
            "press {press}"
        );
        assert!(bound("chat-side-header", cx), "press {press}");
        assert_eq!(
            typed_reaches(&host, cx),
            Vec::<String>::new(),
            "press {press}"
        );
        store.read_with(cx, |s, _| assert!(s.is_thread_open("mirror")));
    }
}

#[test]
fn an_agent_of_an_agent_goes_back_to_it_beside_the_lead() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let (_, ServerEvent::IndexSnapshot(mut index)) = lead_with_agent_index("thread-1") else {
        unreachable!("lead_with_agent_index sends a snapshot");
    };
    let mut nested = index.sessions[2].clone();
    nested.id = "agent-2".into();
    nested.title = "agent-2".into();
    nested.parent_session_id = Some("agent-1".into());
    nested.created_at = 4;
    index.sessions.push(nested);
    host.send([(Topic::Index, ServerEvent::IndexSnapshot(index))]);
    await_restore_update(&shell, cx, |s, _| s.thread_meta("agent-2").is_some());
    let store = store_of(&shell, cx);
    store.update(cx, |s, cx| {
        s.toggle_tab_panel_for("thread-1", RightTab::Agents, cx)
    });
    settle(cx);
    open_agent_from_panel(&shell, &host, cx);
    assert!(bound("right-panel", cx), "the panel stays beside the agent");
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
    assert!(bound("chat-side-header", cx), "the agent beside its lead");
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    store.read_with(cx, |s, _| {
        assert!(s.is_thread_open("thread-1"));
        assert!(s.is_thread_open("agent-1"));
    });
    assert!(!bound("side-back", cx));

    let lead_chat = store.read_with(cx, |s, cx| {
        crate::shell::side_host_for(&s.thread_key("thread-1"), cx)
    });
    open_agent_in(&store, "agent-2", lead_chat, cx);
    serve_thread(&host, "agent-2");
    await_restore_update(&shell, cx, |s, cx| {
        !s.chat_loading_for(Some("agent-2"), cx) && s.timeline_settled_for("agent-2")
    });
    settle(cx);
    store.read_with(cx, |s, _| {
        assert_eq!(
            s.side_target_for("thread-1"),
            Some(crate::conversation_ui::SideTarget::Thread("agent-2".into()))
        )
    });
    assert!(bound("side-close", cx));

    click_settle("side-back", cx);
    serve_and_load(&shell, &host, "agent-1", cx);
    store.read_with(cx, |s, _| {
        assert_eq!(
            s.side_target_for("thread-1"),
            Some(crate::conversation_ui::SideTarget::Thread("agent-1".into()))
        );
        assert!(!s.is_thread_open("agent-2"));
    });
    assert!(!bound("side-back", cx));

    click_settle("side-close", cx);
    assert!(!bound("chat-side-header", cx));
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
    assert!(bound("right-panel", cx), "the panel stays");
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    store.read_with(cx, |s, _| {
        assert!(s.is_thread_open("thread-1"));
        assert!(!s.is_thread_open("agent-1"));
        assert_eq!(s.side_target_for("thread-1"), None);
    });
}

#[test]
fn an_agent_in_a_compact_window_takes_its_leads_place() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_lead_with_agent(cx);
    as_mobile(cx);
    let store = store_of(&shell, cx);
    store.update(cx, |s, cx| {
        s.toggle_tab_panel_for("thread-1", RightTab::Agents, cx)
    });
    settle(cx);
    open_agent_from_panel(&shell, &host, cx);
    assert!(bound("chat-side-header", cx));

    resize(cx, 600.);
    settle(cx);
    assert!(shell.read_with(cx, |s, cx| s.compact(cx)));
    assert!(!bound("chat-side-header", cx));
    store.read_with(cx, |s, _| {
        assert!(s.is_thread_open("thread-1"));
        assert!(!s.is_thread_open("agent-1"));
    });
    resize(cx, 2000.);
    settle(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
    assert!(bound("chat-side-header", cx));
    store.read_with(cx, |s, _| assert!(s.is_thread_open("agent-1")));
    click_settle("side-close", cx);

    resize(cx, 600.);
    settle(cx);
    let lead_chat = store.read_with(cx, |s, cx| {
        crate::shell::side_host_for(&s.thread_key("thread-1"), cx)
    });
    open_agent_in(&store, "agent-1", lead_chat, cx);
    serve_thread(&host, "agent-1");
    await_restore_update(&shell, cx, |s, cx| {
        !s.chat_loading_for(Some("agent-1"), cx) && s.timeline_settled_for("agent-1")
    });
    settle(cx);
    store.read_with(cx, |s, _| assert!(s.is_thread_open("agent-1")));
    assert!(!bound("chat-side-header", cx));

    tap_settle(bounds("compact-back", cx).center(), cx);
    store.read_with(cx, |s, _| {
        assert!(s.is_thread_open("thread-1"));
        assert!(!s.is_thread_open("agent-1"));
    });
    assert!(bound("compact-thread-page", cx));

    resize(cx, 393.);
    settle(cx);
    tap_settle(bounds("agents-pill", cx).center(), cx);
    assert!(bound("touch-picker-content", cx), "the Agents sheet");
    assert!(bound("agent-row-agent-1", cx), "the agent's row");
}

#[test]
fn a_layout_fills_its_panes_from_the_focused_one() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    choose_from_palette(&shell, &PaneLayout::Columns.label(), cx);
    settle(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into()), None]);
    assert!(bound("waiting-pane", cx));
    assert_eq!(keyboard_pane(&shell, cx), Some(0));

    keys("secondary-alt-right secondary-2", cx);
    serve_thread(&host, "thread-2");
    await_loaded(&shell, "thread-2", cx);
    draw(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("thread-2".into())]
    );
    for command in [crate::tr!("panes.zoom"), crate::tr!("panes.unzoom")] {
        choose_from_palette(&shell, &command, cx);
        settle(cx);
        assert_eq!(keyboard_pane(&shell, cx), Some(1), "{command}");
    }
    assert_eq!(typed_reaches(&host, cx), ["thread-2"], "the caret is back");

    choose_from_palette(&shell, &PaneLayout::Single.label(), cx);
    settle(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-2".into())]);
    store_of(&shell, cx).read_with(cx, |s, _| {
        assert!(s.is_thread_open("thread-2"));
        assert!(!s.is_thread_open("thread-1"));
    });

    keys("secondary-alt-2", cx);
    draw(cx);
    settle(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-2".into()), None]);
}

#[test]
fn a_pane_menu_row_hands_the_keyboard_to_the_composer() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    open_beside_from_list(&shell, &host, "sidebar-thread-thread-2", "thread-2", cx);
    click("pane-menu", cx);
    let pane = keyboard_pane(&shell, cx).expect("the menu's pane has the keyboard");
    click("menu-item-3", cx);
    assert!(
        shell.read_with(cx, |s, _| s
            .column
            .as_ref()
            .expect("attached")
            .zoom
            .is_zoomed()),
        "the row ran"
    );
    assert_eq!(keyboard_pane(&shell, cx), Some(pane));
    let thread = pane_threads(&shell, cx)[pane].clone().expect("a thread");
    assert_eq!(typed_reaches(&host, cx), [thread], "the caret is back");
}

#[test]
fn spreading_agents_leaves_settled_ones_and_a_runs_agents_out() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let (_, ServerEvent::IndexSnapshot(mut index)) = panes_index(&[]) else {
        unreachable!("panes_index sends a snapshot");
    };
    for (id, created_at, settled_at, run) in [
        ("agent-old", 1, None, None),
        ("agent-new", 2, None, None),
        ("agent-of-a-run", 3, None, Some("run")),
        ("agent-settled", 3, Some(4), None),
    ] {
        let mut agent = index.sessions[1].clone();
        agent.id = id.into();
        agent.title = id.into();
        agent.parent_session_id = Some("thread-1".into());
        agent.created_at = created_at;
        agent.settled_at = settled_at;
        agent.workflow_run = run.map(str::to_owned);
        index.sessions.push(agent);
    }
    host.send([(Topic::Index, ServerEvent::IndexSnapshot(index))]);
    await_restore_update(&shell, cx, |s, _| s.thread_meta("agent-settled").is_some());
    draw(cx);

    choose_from_palette(&shell, &PaneLayout::SpreadAgents.label(), cx);
    settle(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [
            Some("thread-1".into()),
            Some("agent-new".into()),
            Some("agent-old".into())
        ]
    );
}

#[test]
fn tabbing_in_a_zoomed_pane_never_reaches_the_panes_it_covers() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, _host, cx) = mount_panes(cx);
    keys("secondary-d", cx);
    settle(cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(1));
    keys("secondary-shift-enter", cx);
    settle(cx);
    for key in ["tab", "shift-tab"] {
        let mut visited = Vec::new();
        loop {
            keys(key, cx);
            draw(cx);
            assert_eq!(keyboard_pane(&shell, cx), Some(1), "{key}");
            let focus = cx.update(|window, cx| window.focused(cx).unwrap().downgrade());
            if visited.contains(&focus) {
                break;
            }
            visited.push(focus);
        }
    }

    keys("secondary-shift-enter", cx);
    settle(cx);
    assert!(!bound("zoomed-pane", cx));
    assert_eq!(
        keyboard_pane(&shell, cx),
        Some(1),
        "still in the pane, now in its slot"
    );
    let reached = (0..60).any(|_| {
        keys("tab", cx);
        draw(cx);
        keyboard_pane(&shell, cx) == Some(0)
    });
    assert!(
        reached,
        "back in its slot, Tab reaches the other pane again"
    );
}

#[test]
fn splitting_a_thread_shows_and_drops_its_draft() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let store = store_of(&shell, cx);
    draw(cx);
    let _ = sent(&host);

    keys("secondary-d", cx);
    draw(cx);
    keys("secondary-alt-left", cx);
    draw(cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    ack_draft(&host, "draft-dropped");
    cx.flush();
    draw(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into()), None]);
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    tap_settle(bounds("waiting-pane-close", cx).center(), cx);

    let _ = sent(&host);
    keys("secondary-d", cx);
    draw(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into()), None]);
    assert!(bound("waiting-pane", cx));
    answer_draft(&shell, &host, "draft-1", cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(1));
    settle(cx);
    assert!(!bound("waiting-pane", cx));
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("draft-1".into())]
    );
    assert_eq!(keyboard_pane(&shell, cx), Some(1));
    store.read_with(cx, |s, _| {
        assert!(s.is_thread_open("draft-1"));
        assert!(s.is_thread_open("thread-1"));
    });

    keys("secondary-alt-left", cx);
    draw(cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    assert_eq!(page_id(&shell, cx), Some("thread-1".into()));
}

#[test]
fn splitting_a_draft_leaves_the_new_pane_waiting_and_closes() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    serve_status(&host, "thread-1", true);
    await_restore_update(&shell, cx, |s, cx| {
        s.session_status_for(Some("thread-1"), cx)
            .is_some_and(|st| st.draft)
    });
    draw(cx);
    let _ = sent(&host);

    let split = |cx: &mut Driver| {
        keys("secondary-d", cx);
        settle(cx);
        assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into()), None]);
        assert_eq!(keyboard_pane(&shell, cx), Some(1));
        assert!(bound("waiting-pane", cx));
    };
    let closed = |cx: &mut Driver, how: &str| {
        settle(cx);
        assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())], "{how}");
    };

    split(cx);
    assert!(!sent(&host).iter().any(|p| matches!(
        p,
        ClientPayload::Command(Command::StartDraft { .. } | Command::StartScratchDraft)
    )));
    tap(bounds("waiting-pane-close", cx).center(), cx);
    closed(cx, "corner button");
    assert!(!bound("waiting-pane-close", cx));

    for close_key in ["secondary-shift-w", "escape"] {
        split(cx);
        keys(close_key, cx);
        draw(cx);
        closed(cx, close_key);
    }

    split(cx);
    keys("secondary-2", cx);
    draw(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("thread-2".into())]
    );
    store_of(&shell, cx).read_with(cx, |s, _| {
        assert!(s.is_thread_open("thread-2"));
        assert!(s.is_thread_open("thread-1"));
    });
}

#[test]
fn closing_other_panes_leaves_the_focused_one() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    open_beside_from_list(&shell, &host, "sidebar-thread-thread-2", "thread-2", cx);
    keys("secondary-shift-d", cx);
    draw(cx);
    answer_draft(&shell, &host, "draft-1", cx);
    settle(cx);
    keys("secondary-alt-up", cx);
    draw(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [
            Some("thread-1".into()),
            Some("thread-2".into()),
            Some("draft-1".into())
        ]
    );
    assert_eq!(keyboard_pane(&shell, cx), Some(1));

    keys("secondary-alt-w", cx);
    settle(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-2".into())]);
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    store_of(&shell, cx).read_with(cx, |s, _| {
        assert!(s.is_thread_open("thread-2"));
        assert!(!s.is_thread_open("thread-1"));
        assert!(!s.is_thread_open("draft-1"));
    });
    assert!(bound("sidebar-thread-thread-1", cx));
}

#[test]
fn a_click_on_a_loading_or_catching_up_pane_gives_it_the_keyboard() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    for catching_up in [true, false] {
        let (shell, host, cx) = mount_panes(cx);
        let store = store_of(&shell, cx);
        let click_at = |at: fuju::Point, modifiers, cx: &mut Driver| {
            cx.move_to(at, modifiers);
            draw(cx);
            cx.click_at(at, modifiers);
            settle(cx);
        };
        let row = |id: &'static str, cx: &mut Driver| bounds(id, cx).center();
        let alt = fuju::Modifiers {
            alt: true,
            ..Default::default()
        };
        let right_thread = if catching_up {
            click_at(row("sidebar-thread-thread-2", cx), Default::default(), cx);
            serve_and_load(&shell, &host, "thread-2", cx);
            click_at(row("sidebar-thread-thread-1", cx), alt, cx);
            "thread-1"
        } else {
            click_at(row("sidebar-thread-thread-2", cx), alt, cx);
            "thread-2"
        };
        keys("secondary-alt-left", cx);
        settle(cx);
        assert_eq!(keyboard_pane(&shell, cx), Some(0));
        store.read_with(cx, |s, cx| {
            assert_eq!(s.chat_loading_for(Some(right_thread), cx), !catching_up);
            if catching_up {
                assert!(!s.timeline_settled_for(right_thread));
            }
        });

        let right = pane_bounds(&shell, cx)[1];
        click_at(right.center(), Default::default(), cx);
        assert_eq!(keyboard_pane(&shell, cx), Some(1));
        assert_eq!(page_id(&shell, cx), Some(right_thread.into()));

        serve_thread(&host, right_thread);
        await_restore_update(&shell, cx, |s, cx| {
            !s.chat_loading_for(Some(right_thread), cx) && s.timeline_settled_for(right_thread)
        });
        settle(cx);
        assert_eq!(typed_reaches(&host, cx), [right_thread]);
    }
}

#[cfg(not(target_os = "windows"))]
#[test]
fn each_pane_has_a_drawer_of_its_own() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let store = store_of(&shell, cx);
    serve_changed_turn(&host, "thread-1", "left.rs");
    side_by_side(
        &shell,
        || {
            serve_spawning(&host, "thread-2", &["spawn-1"]);
            host.send1(
                Topic::SessionPlan {
                    session_id: "thread-2".into(),
                },
                ServerEvent::SessionPlanReplaced(tcode_protocol::SessionPlan {
                    session_id: "thread-2".into(),
                    steps: vec![agent::PlanStep {
                        step: "Right".into(),
                        status: agent::PlanStepStatus::Pending,
                    }],
                    explanation: None,
                }),
            );
        },
        cx,
    );
    settle(cx);
    let panes = pane_bounds(&shell, cx);
    let inside = |pane: fuju::Rect, b: fuju::Rect| {
        pane.x <= b.x && b.right() <= pane.right() && pane.y <= b.y && b.bottom() <= pane.bottom()
    };

    let agents = bounds("agents-panel", cx);
    assert!(panes[1].contains(agents.center()));
    tap_settle(agents.center(), cx);
    assert_eq!(panel_of(&store, "thread-2", cx), Some(RightTab::Agents));
    assert_eq!(panel_of(&store, "thread-1", cx), None);
    assert_eq!(keyboard_pane(&shell, cx), Some(0), "the panel leaves it");
    assert!(
        bound("agent-row-spawn-1", cx),
        "the panel lists the agents of the thread whose toggle was pressed"
    );
    click_settle("diff-close", cx);
    assert_eq!(panel_of(&store, "thread-2", cx), None);
    assert_eq!(keyboard_pane(&shell, cx), Some(0), "still where it was");

    let right_diff = bounds("diff-panel", cx);
    assert!(panes[1].contains(right_diff.center()));
    let left_diff = fuju::Point::new(
        panes[0].right() - (panes[1].right() - right_diff.center().x),
        right_diff.center().y,
    );
    cx.move_to(left_diff, Default::default());
    draw(cx);
    tap_settle(left_diff, cx);
    draw_until(cx, &host, "diff-line-new-left.rs-1", None);
    let drawer = bounds("right-panel", cx);
    assert!(inside(panes[0], drawer), "{drawer:?} in {panes:?}");
    assert_eq!(panel_of(&store, "thread-2", cx), None);

    let plan = bounds("plan-panel", cx);
    assert!(panes[1].contains(plan.center()));
    cx.move_to(plan.center(), Default::default());
    draw(cx);
    tap_settle(plan.center(), cx);
    assert_eq!(panel_of(&store, "thread-1", cx), Some(RightTab::Diff));
    assert_eq!(panel_of(&store, "thread-2", cx), Some(RightTab::Plan));
    let diff = bounds("diff-line-new-left.rs-1", cx);
    let step = bounds("plan-step-0:Right", cx);
    assert!(inside(panes[0], diff), "{diff:?} in {panes:?}");
    assert!(inside(panes[1], step), "{step:?} in {panes:?}");

    keys("secondary-alt-shift-right", cx);
    settle(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-2".into()), Some("thread-1".into())]
    );
    draw_until(cx, &host, "diff-line-new-left.rs-1", None);
    let diff = bounds("diff-line-new-left.rs-1", cx);
    let step = bounds("plan-step-0:Right", cx);
    assert!(inside(panes[1], diff), "{diff:?} in {panes:?}");
    assert!(inside(panes[0], step), "{step:?} in {panes:?}");
}

#[test]
fn a_width_dragged_in_one_drawer_is_every_drawers() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let store = store_of(&shell, cx);
    side_by_side(&shell, || serve_thread(&host, "thread-2"), cx);
    resize(cx, 2600.);
    settle(cx);
    let open = |thread: &str, cx: &mut Driver| {
        toggle_panel(&store, thread, RightTab::Plan, cx);
        bounds("right-panel", cx)
    };
    let first = open("thread-1", cx);
    let from = fuju::Point::new(first.x, 400.);
    drag_point(from, from + fuju::Point::new(60., 0.), true, cx);
    settle(cx);
    let chosen = bounds("right-panel", cx).width;
    assert!(chosen < first.width, "the edge shrinks the panel");

    store.update(cx, |s, cx| s.close_right_panel_for(Some("thread-1"), cx));
    settle(cx);
    assert_eq!(
        open("thread-2", cx).width,
        chosen,
        "the other pane's drawer"
    );
}

#[test]
fn a_changed_file_opens_the_diff_of_the_thread_of_its_own_pane() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let store = store_of(&shell, cx);
    resize(cx, 3200.);
    side_by_side(
        &shell,
        || {
            serve_thread(&host, "thread-2");
            serve_changed_turn(&host, "thread-2", "src/lib.rs");
        },
        cx,
    );
    settle(cx);
    let row = bounds("changed-file-row-file-src/lib.rs", cx);
    assert!(pane_bounds(&shell, cx)[1].contains(row.center()));
    cx.move_to(row.center(), Default::default());
    draw(cx);
    click_point(row.center(), cx);
    store.read_with(cx, |s, cx| {
        assert!(s.is_thread_open("thread-2"));
        assert_eq!(s.diff_selected_turn_for(Some("thread-2"), cx), Some(0));
    });
    assert_eq!(panel_of(&store, "thread-2", cx), Some(RightTab::Diff));
    assert_eq!(panel_of(&store, "thread-1", cx), None);
    settle(cx);
    assert_eq!(
        keyboard_pane(&shell, cx),
        Some(0),
        "the keyboard stays where it was, not lost with the row"
    );
}

#[test]
fn the_way_back_to_a_lead_stays_in_its_own_pane() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let store = store_of(&shell, cx);
    let (_, ServerEvent::IndexSnapshot(mut index)) = panes_index(&[]) else {
        unreachable!("panes_index sends a snapshot");
    };
    let mut agent = index.sessions[1].clone();
    agent.id = "agent-1".into();
    agent.title = "agent-1".into();
    agent.parent_session_id = Some("thread-2".into());
    index.sessions.push(agent);
    host.send([(Topic::Index, ServerEvent::IndexSnapshot(index))]);
    await_restore_update(&shell, cx, |s, _| s.thread_meta("agent-1").is_some());
    side_by_side(&shell, || serve_thread(&host, "thread-2"), cx);

    keys("secondary-alt-right", cx);
    settle(cx);
    store.update(cx, |s, cx| s.show_thread("agent-1".into(), cx));
    settle(cx);
    serve_and_load(&shell, &host, "agent-1", cx);
    keys("secondary-alt-left", cx);
    settle(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("agent-1".into())]
    );
    assert_eq!(keyboard_pane(&shell, cx), Some(0));

    let link = bounds("agent-parent-link", cx);
    press_with_a_frame_between(link.center(), cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("thread-2".into())]
    );
    assert_eq!(keyboard_pane(&shell, cx), Some(1));
}

#[test]
fn swapping_and_moving_panes_updates_order_and_focus() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    open_beside_from_list(&shell, &host, "sidebar-thread-thread-2", "thread-2", cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(1));
    cx.type_text("half a thought");
    draw(cx);

    keys("secondary-alt-shift-left", cx);
    draw(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-2".into()), Some("thread-1".into())]
    );
    assert_eq!(keyboard_pane(&shell, cx), Some(1), "the keyboard stays");
    assert_eq!(typed_reaches(&host, cx), ["thread-1"], "on thread-1");
    let left = shell.read_with(cx, |s, cx| {
        s.column.as_ref().expect("attached").all_panes(cx)[0].clone()
    });
    type_into(&left, cx);
    keys("enter", cx);
    draw(cx);
    assert_eq!(
        turns_sent(&host),
        [("thread-2".to_owned(), "half a thought".to_owned())]
    );

    keys("secondary-alt-right", cx);
    draw(cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(1));
    let mac = cx.update(|_, cx| cx.apple_keys());
    keys(if mac { "cmd-ctrl-left" } else { "alt-left" }, cx);
    settle(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("thread-2".into())]
    );
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    store_of(&shell, cx).read_with(cx, |s, _| {
        assert!(s.is_thread_open("thread-1"));
        assert!(s.is_thread_open("thread-2"));
    });
}

#[test]
fn pane_keys_in_a_terminal_leave_the_panes_alone() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, _host, cx) = mount_panes(cx);
    store_of(&shell, cx).update(cx, |s, cx| {
        s.toggle_terminal_panel_for("thread-1".into(), cx)
    });
    draw(cx);
    let terminal = shell.read_with(cx, |s, cx| {
        s.column
            .as_ref()
            .expect("attached")
            .chat(cx)
            .read(cx)
            .terminal_drawer()
            .focus_handle(cx)
    });
    cx.update(|w, cx| w.focus(&terminal, cx));
    draw(cx);
    cx.update(|w, _| assert!(terminal.is_focused(w), "the terminal has the keyboard"));

    keys("secondary-alt-2 secondary-d", cx);
    settle(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
    cx.update(|w, _| assert!(terminal.is_focused(w)));
}

#[test]
fn a_split_without_room_is_refused() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    resize(cx, 1200.);
    draw(cx);
    let _ = sent(&host);
    keys("secondary-d", cx);
    draw(cx);
    answer_draft(&shell, &host, "draft-1", cx);
    settle(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("draft-1".into())]
    );
    keys("secondary-shift-w", cx);
    settle(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);

    resize(cx, SIDEBAR_WIDTH + 2. * PANE_MIN_WIDTH - 10.);
    draw(cx);
    let pane = only_pane(&shell, cx);
    drag_row("sidebar-thread-thread-2", pane.center(), cx);
    assert!(bound("pane-drop-indicator", cx));
    let edge = fuju::Point::new(pane.right() - 20., pane.center().y);
    cx.move_to(edge, Default::default());
    settle(cx);
    assert!(!bound("pane-drop-indicator", cx));
    cx.release(edge, PointerButton::Primary, Default::default());
    draw(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
    let _ = sent(&host);

    keys("secondary-d", cx);
    draw(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
    assert!(
        !sent(&host)
            .iter()
            .any(|p| matches!(p, ClientPayload::Command(Command::StartScratchDraft)))
    );

    keys("secondary-shift-d", cx);
    draw(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into()), None]);
}

#[test]
fn an_archived_agent_or_background_thread_closes_its_pane() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    {
        let (shell, host, cx) = mount_panes(cx);
        open_beside_from_list(&shell, &host, "sidebar-thread-thread-2", "thread-2", cx);
        assert_eq!(keyboard_pane(&shell, cx), Some(1));
        host.send([panes_index(&["thread-1"])]);
        await_restore_update(&shell, cx, |s, _| !s.is_thread_open("thread-1"));
        draw(cx);
        settle(cx);
        assert_eq!(pane_threads(&shell, cx), [Some("thread-2".into())]);
        assert_eq!(keyboard_pane(&shell, cx), Some(0));
        store_of(&shell, cx).read_with(cx, |s, _| assert!(s.is_thread_open("thread-2")));
    }

    let (shell, host, cx) = mount_lead_with_agent(cx);
    let store = store_of(&shell, cx);
    let archive_agent = |archived: bool| {
        let (_, ServerEvent::IndexSnapshot(mut index)) = lead_with_agent_index("thread-1") else {
            unreachable!("the index is a snapshot");
        };
        index
            .sessions
            .iter_mut()
            .find(|m| m.id == "agent-1")
            .expect("the agent")
            .archived_at = archived.then_some(3);
        (Topic::Index, ServerEvent::IndexSnapshot(index))
    };
    cx.update(|w, cx| {
        w.dispatch_action(
            Box::new(OpenInNewPane(store.read(cx).thread_key("agent-1"))),
            cx,
        )
    });
    draw(cx);
    serve_and_load(&shell, &host, "agent-1", cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("agent-1".into())]
    );
    assert_eq!(keyboard_pane(&shell, cx), Some(1));

    host.send([archive_agent(true)]);
    await_restore_update(&shell, cx, |s, _| !s.is_thread_open("agent-1"));
    settle(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);

    host.send([archive_agent(false)]);
    await_restore_update(&shell, cx, |s, _| {
        s.sidebar_sessions().iter().any(|m| m.id == "agent-1")
    });
    store.update(cx, |s, cx| s.show_thread("agent-1".into(), cx));
    serve_and_load(&shell, &host, "agent-1", cx);
    assert_eq!(pane_threads(&shell, cx), [Some("agent-1".into())]);

    host.send([archive_agent(true)]);
    await_restore_update(&shell, cx, |s, _| !s.is_thread_open("agent-1"));
    draw(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
}

#[test]
fn closing_a_pane_focuses_its_neighbours_thread() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    assert!(!bound("pane-close", cx), "a lone pane");
    keys("secondary-shift-d", cx);
    settle(cx);
    assert!(bound("pane-close", cx), "the pane's close button");
    keys("secondary-shift-w", cx);
    settle(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
    assert!(!bound("pane-close", cx), "gone with the second pane");

    let _ = sent(&host);
    keys("secondary-shift-d", cx);
    draw(cx);
    answer_draft(&shell, &host, "draft-1", cx);
    settle(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("draft-1".into())]
    );
    keys("secondary-alt-up", cx);
    draw(cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    tap_settle(bounds("pane-close", cx).center(), cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
    store_of(&shell, cx).read_with(cx, |s, _| {
        assert!(s.is_thread_open("thread-1"));
        assert!(!s.is_thread_open("draft-1"));
    });

    keys("secondary-d", cx);
    draw(cx);
    answer_draft(&shell, &host, "draft-2", cx);
    keys("secondary-alt-left", cx);
    draw(cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(0));

    keys("secondary-shift-w", cx);
    settle(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("draft-2".into())]);
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    store_of(&shell, cx).read_with(cx, |s, _| {
        assert!(s.is_thread_open("draft-2"));
        assert!(!s.is_thread_open("thread-1"));
    });
    assert!(bound("sidebar-thread-thread-1", cx));

    keys("secondary-shift-w", cx);
    draw(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("draft-2".into())],
        "the last pane stays"
    );
}

#[test]
fn a_press_anywhere_in_a_pane_makes_it_current() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_lead_with_agent(cx);
    let (_, ServerEvent::IndexSnapshot(mut index)) = lead_with_agent_index("thread-1") else {
        unreachable!("an index")
    };
    let mut third = index.sessions[1].clone();
    third.id = "thread-3".into();
    third.title = "thread-3".into();
    third.updated_at = 0;
    index.sessions.push(third);
    host.send([(Topic::Index, ServerEvent::IndexSnapshot(index))]);
    await_restore_update(&shell, cx, |s, _| s.thread_meta("thread-3").is_some());
    open_beside_from_list(&shell, &host, "sidebar-thread-thread-2", "thread-2", cx);
    let store = store_of(&shell, cx);
    let panes = pane_bounds(&shell, cx);
    let current = |left: bool, what: &str, cx: &mut Driver| {
        let thread = if left { "thread-1" } else { "thread-2" };
        assert_eq!(
            shell
                .read_with(cx, |s, cx| s.page_thread(cx).map(|t| t.session_id))
                .as_deref(),
            Some(thread),
            "{what}"
        );
    };
    current(false, "the pane it opened in", cx);

    cx.click_at(panes[0].center(), Default::default());
    draw(cx);
    current(true, "the left timeline", cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(0));

    let toggle = bounds("toggle-sidebar", cx);
    assert!(
        panes[1].contains(toggle.center()),
        "{toggle:?} in {panes:?}"
    );
    press_only(toggle.center(), cx);
    current(false, "a control in the right header", cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(0), "the keyboard stays");
    cx.update(|w, cx| w.blur(cx));
    draw(cx);
    current(false, "the keyboard leaving", cx);

    store.update(cx, |s, cx| {
        s.toggle_tab_panel_for("thread-1", RightTab::Diff, cx)
    });
    settle(cx);
    current(false, "a drawer opening elsewhere", cx);
    press_only(bounds("right-panel", cx).center(), cx);
    current(true, "its drawer", cx);
    store.update(cx, |s, cx| {
        s.toggle_tab_panel_for("thread-1", RightTab::Diff, cx)
    });
    settle(cx);

    let chat = shell.read_with(cx, |s, cx| {
        s.column.as_ref().unwrap().panes(cx)[0].read(cx).chat()
    });
    open_agent_in(&store, "agent-1", Some(chat.clone()), cx);
    serve_thread(&host, "agent-1");
    await_restore_update(&shell, cx, |s, _| s.timeline_settled_for("agent-1"));
    settle(cx);
    press_only(panes[1].center(), cx);
    current(false, "the right timeline", cx);
    press_only(bounds("chat-side-title", cx).center(), cx);
    current(true, "the agent's card", cx);

    press_only(panes[1].center(), cx);
    store.update(cx, |s, cx| s.show_thread("thread-3".into(), cx));
    settle(cx);
    assert_eq!(
        pane_threads(&shell, cx)[1],
        Some("thread-3".into()),
        "the next thread lands in the current pane"
    );
    serve_and_load(&shell, &host, "thread-3", cx);

    click("sidebar-thread-thread-1", cx);
    settle(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("thread-3".into())]
    );
    assert_eq!(typed_reaches(&host, cx), ["thread-1"]);
    press_only(bounds("toggle-sidebar", cx).center(), cx);
    assert_eq!(typed_reaches(&host, cx), ["thread-1"]);
    click("sidebar-thread-thread-2", cx);
    serve_and_load(&shell, &host, "thread-2", cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("thread-2".into())]
    );

    tap_settle(panes[0].center(), cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    press_only(bounds("toggle-sidebar", cx).center(), cx);
    assert_eq!(page_id(&shell, cx).as_deref(), Some("thread-2"));
    keys("secondary-shift-enter", cx);
    settle(cx);
    current(true, "the pane zoomed", cx);
}

#[test]
fn a_restored_thread_takes_the_keyboard_once_loaded() {
    let cx = &mut crate::test_frames::Driver::new();
    cx.set_active(false);
    let _g = locale();
    let (shell, host, _, cx) =
        mount_restored_at_width(cx, &["hosts", "threads", "thread"], true, 1024., "plan");
    assert!(!cx.update(|w, _| w.is_active()));
    assert!(bound("baseline-loading", cx));
    restore_index(&shell, &host, true, cx);
    restore_status(&shell, &host, cx);
    host.send([
        ev_settings(tcode_core::settings::Settings {
            language: Some(crate::LANGUAGE_ENGLISH.into()),
            ..Default::default()
        }),
        ev_plan("thread-a"),
        ev_snap("thread-a", 0, Vec::new()),
    ]);
    await_restore_update(&shell, cx, |store, _| store.baseline_ready());
    draw(cx);
    assert!(!cx.update(|w, _| w.is_active()));
    assert_eq!(typed_reaches(&host, cx), ["thread-a"]);
}

#[test]
fn an_unasked_thread_takes_only_a_keyboard_nothing_holds() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let store = store_of(&shell, cx);
    cx.update(|w, cx| w.blur(cx));
    store.update(cx, |s, cx| s.put_back_thread("thread-2".into(), cx));
    serve_thread(&host, "thread-2");
    await_loaded(&shell, "thread-2", cx);
    draw(cx);
    assert_eq!(typed_reaches(&host, cx), ["thread-2"], "nothing held it");

    let state = shell.read_with(cx, |s, _| s.window_state());
    state.update(cx, |s, cx| s.open_palette(cx));
    settle(cx);
    let palette = shell.read_with(cx, |s, cx| s.palette.focus_handle(cx));
    let query_held = |cx: &mut Driver| {
        cx.update(|w, cx| palette.contains_focused(w, cx) && !palette.is_focused(w))
    };
    assert!(query_held(cx));
    serve_thread(&host, "thread-1");
    store.update(cx, |s, cx| s.put_back_thread("thread-1".into(), cx));
    await_loaded(&shell, "thread-1", cx);
    settle(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
    assert!(query_held(cx), "it keeps the keyboard");
    state.update(cx, |s, cx| s.close_palette(cx));
    settle(cx);

    open_beside_from_list(&shell, &host, "sidebar-thread-thread-2", "thread-2", cx);
    cx.update(|w, cx| w.blur(cx));
    store.update(cx, |s, cx| s.put_back_thread("thread-2".into(), cx));
    settle(cx);
    assert_eq!(keyboard_pane(&shell, cx), None);
}

#[test]
fn search_opens_before_the_first_click_and_leaves_an_open_dialog_in_charge() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, _host, cx) = mount(cx);
    let state = shell.read_with(cx, |s, _| s.window_state());
    settle(cx);
    cx.keys("secondary-k");
    settle(cx);
    assert!(state.read_with(cx, |state, _| state.palette_open));
    cx.keys("escape");
    settle(cx);
    assert!(!state.read_with(cx, |state, _| state.palette_open));
    cx.update(|window, cx| window.open_dialog(cx, |dialog, _, _| dialog));
    settle(cx);
    cx.keys("secondary-k");
    settle(cx);
    assert!(!state.read_with(cx, |state, _| state.palette_open));
    assert!(cx.update(|window, cx| crate::overlay::dialog_open(window, cx)));
}

#[test]
fn closing_the_palette_or_a_dialog_returns_the_keyboard() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let state = shell.read_with(cx, |s, _| s.window_state());
    state.update(cx, |s, cx| s.open_palette(cx));
    settle(cx);
    state.update(cx, |s, cx| s.close_palette(cx));
    draw(cx);
    assert_eq!(typed_reaches(&host, cx), ["thread-1"], "the palette left");

    cx.update(|w, cx| {
        w.blur(cx);
        w.open_dialog(cx, |dialog, _, _| dialog);
    });
    draw(cx);
    cx.update(|w, cx| w.close_dialog(cx));
    draw(cx);
    assert_eq!(typed_reaches(&host, cx), ["thread-1"], "the dialog closed");
}

#[test]
fn a_shown_thread_lands_by_the_placement_order() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let store = store_of(&shell, cx);
    open_beside_from_list(&shell, &host, "sidebar-thread-thread-2", "thread-2", cx);

    store.update(cx, |s, cx| s.show_thread("thread-1".into(), cx));
    draw(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("thread-2".into())],
        "a thread a pane shows stays there"
    );
    assert_eq!(keyboard_pane(&shell, cx), Some(0));

    store.update(cx, |s, cx| {
        s.show_thread_replacing("thread-3".into(), Some("thread-2".into()), cx)
    });
    serve_thread(&host, "thread-3");
    await_loaded(&shell, "thread-3", cx);
    draw(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-1".into()), Some("thread-3".into())],
        "the asking control's pane, with the keyboard in the other"
    );
    assert_eq!(keyboard_pane(&shell, cx), Some(1));
    store.read_with(cx, |s, _| {
        assert!(!s.is_thread_open("thread-2"), "the thread it replaced")
    });

    store.update(cx, |s, cx| s.show_thread("thread-1".into(), cx));
    draw(cx);
    cx.update(|w, cx| w.blur(cx));
    store.update(cx, |s, cx| s.show_thread("thread-2".into(), cx));
    serve_thread(&host, "thread-2");
    await_loaded(&shell, "thread-2", cx);
    draw(cx);
    assert_eq!(
        pane_threads(&shell, cx),
        [Some("thread-2".into()), Some("thread-3".into())],
        "the current pane, with the keyboard nowhere"
    );
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
}

#[test]
fn choosing_an_agent_shown_beside_its_lead_selects_its_card() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_lead_with_agent(cx);
    let store = store_of(&shell, cx);
    let chat = shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().chat(cx));
    open_agent_in(&store, "agent-1", Some(chat.clone()), cx);
    settle(cx);
    cx.update(|w, cx| chat.update(cx, |chat, cx| chat.focus_composer(w, cx)));
    draw(cx);

    store.update(cx, |s, cx| s.show_thread("agent-1".into(), cx));
    draw(cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".into())]);
    assert_eq!(keyboard_pane(&shell, cx), Some(0));
    assert_eq!(
        typed_reaches(&host, cx),
        Vec::<String>::new(),
        "the lead's composer let it go"
    );
}

#[test]
fn dropped_files_from_client_host_route_to_the_pane_under_the_pointer() {
    let cx = &mut crate::test_frames::Driver::new();
    use tcode_client::host::{DroppedFiles, PickedEntry, PickedFile};
    use tcode_protocol::Query;

    let _g = locale();
    let (drop_tx, drop_rx) = async_channel::unbounded();
    let mut client_host = crate::test_client::TestHost::named("Chrome", "browser");
    client_host.platform = Some("Linux".into());
    client_host.drops = Some(drop_rx);
    let client: Rc<dyn ClientHost> = Rc::new(client_host);
    let (shell, host, cx) = mount_panes_with(cx, Some(client));

    open_beside_from_list(&shell, &host, "sidebar-thread-thread-2", "thread-2", cx);
    let panes = pane_bounds(&shell, cx);
    assert_eq!(panes.len(), 2);
    tap(panes[0].center(), cx);
    assert_eq!(keyboard_pane(&shell, cx), Some(0));

    let drain_uploads = |host: &MountedShell| -> Vec<(String, String, u64)> {
        std::iter::from_fn(|| host.outgoing.try_recv().ok())
            .filter_map(|line| match decode_client_line(&line).ok()?.payload {
                ClientPayload::Query(Query::BeginUpload {
                    session_id,
                    name,
                    size,
                }) => Some((session_id, name, size)),
                _ => None,
            })
            .collect()
    };
    let _ = drain_uploads(&host);
    let drop_to = |pt: fuju::Point, entries: Vec<PickedEntry>, cx: &mut Driver| {
        drop_tx
            .try_send(DroppedFiles {
                position: Some((pt.x, pt.y)),
                entries,
            })
            .unwrap();
        cx.flush();
        draw(cx);
    };
    let txt = |name: &str, bytes: &[u8]| {
        PickedEntry::Bytes(PickedFile {
            name: name.into(),
            mime: "text/plain".into(),
            bytes: bytes.to_vec(),
        })
    };

    let target = panes[1].center();
    drop_to(
        target,
        vec![
            PickedEntry::Directory {
                name: "docs".into(),
            },
            txt("notes.txt", b"hello"),
        ],
        cx,
    );
    assert_eq!(
        drain_uploads(&host),
        vec![("thread-2".into(), "notes.txt".into(), 5)],
        "the valid file uploads to the pane under the drop point despite the folder beside it"
    );
    assert_eq!(keyboard_pane(&shell, cx), Some(1));

    let sidebar_row = bounds("sidebar-thread-thread-1", cx).center();
    drop_to(sidebar_row, vec![txt("ignored.txt", b"x")], cx);
    assert!(
        drain_uploads(&host).is_empty(),
        "drops outside a pane do not attach"
    );

    cx.dispatch_action(TogglePalette);
    draw(cx);
    drop_to(target, vec![txt("blocked.txt", b"x")], cx);
    assert!(
        drain_uploads(&host).is_empty(),
        "drops do not pass through an open modal surface"
    );
}

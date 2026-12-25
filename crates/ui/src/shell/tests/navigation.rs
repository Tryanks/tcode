use super::*;

fn mount_mobile(
    cx: &mut TestAppContext,
) -> (Entity<AppShell>, MountedShell, &mut VisualTestContext) {
    let (shell, host, cx) = mount(cx);
    as_mobile(cx);
    resize(cx, 393.);
    (shell, host, cx)
}

fn back_consumed(shell: &Entity<AppShell>, cx: &mut VisualTestContext) -> bool {
    let consumed = cx.update(|window, cx| shell.update(cx, |shell, cx| shell.back(window, cx)));
    draw(cx);
    consumed
}

#[gpui::test]
fn header_controls_activate_after_pointer_jitter_without_dragging(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount(cx);
    host.send([
        ev_index(Vec::new(), Vec::new()),
        ev_settings(Default::default()),
    ]);
    await_restore_update(&shell, cx, |s, cx| !s.chat_loading_for(None, cx));
    let state = shell.read_with(cx, |s, _| s.window_state());
    for (width, selector) in [(1024., "toggle-sidebar"), (393., "compact-search")] {
        if width < 900. {
            as_mobile(cx);
        }
        resize(cx, width);
        settle(cx);
        let start = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"))
            .center();
        let end = start + gpui::point(px(1.), px(1.));
        let none = gpui::Modifiers::default();
        cx.simulate_mouse_down(start, MouseButton::Left, none);
        cx.simulate_mouse_move(end, Some(MouseButton::Left), none);
        cx.simulate_mouse_up(end, MouseButton::Left, none);
        state.read_with(cx, |s, cx| {
            if width >= 900. {
                assert!(crate::device::DevicePreferences::sidebar_collapsed(cx));
            } else {
                assert!(s.palette_open);
            }
        });
    }
}

#[gpui::test]
fn the_compact_palette_opens_from_threads_and_thread_and_back_takes_the_keyboard_first(
    cx: &mut TestAppContext,
) {
    let _g = locale();
    let (shell, _host, cx) = mount_mobile(cx);
    cx.simulate_resize(size(px(393.), px(852.)));
    settle(cx);
    let state = shell.read_with(cx, |s, _| s.window_state());
    for selector in ["compact-search", "compact-open-palette"] {
        let button = bounds(selector, cx);
        tap(button.center(), cx);
        assert!(state.read_with(cx, |s, _| s.palette_open));
        let history = state.read_with(cx, |s, _| s.history().to_vec());
        tap(gpui::point(px(30.), px(26.)), cx);
        assert!(!state.read_with(cx, |s, _| s.palette_open));
        assert_eq!(state.read_with(cx, |s, _| s.history().to_vec()), history);
        tap(button.center(), cx);
        assert!(state.read_with(cx, |s, _| s.palette_open));
        cx.update(|w, cx| {
            assert!(
                shell
                    .read(cx)
                    .palette
                    .read(cx)
                    .focus_handle(cx)
                    .contains_focused(w, cx)
            )
        });
        crate::test_frames::occlude(
            cx,
            gpui::Edges {
                top: px(47.),
                bottom: px(400.),
                ..Default::default()
            },
        );
        settle(cx);
        assert!(back_consumed(&shell, cx));
        assert!(
            state.read_with(cx, |s, _| s.palette_open),
            "Back dismisses the keyboard first"
        );
        crate::test_frames::occlude(cx, gpui::Edges::default());
        assert!(back_consumed(&shell, cx));
        assert!(!state.read_with(cx, |s, _| s.palette_open));
        state.update(cx, |s, cx| s.go(Destination::Thread, cx));
        settle(cx);
    }
}

#[gpui::test]
fn an_edge_swipe_closes_a_sheet_before_navigating_underneath(cx: &mut TestAppContext) {
    use gpui::TouchPhase::{Ended, Moved, Started};
    let _g = locale();
    let (shell, _host, cx) = mount_mobile(cx);
    cx.update(|w, cx| set_back_target(w.window_handle(), &shell, cx));
    while back_consumed(&shell, cx) {}
    assert!(!cx.cx.update(can_swipe_back));
    shell.update(cx, |s, cx| s.go(Destination::Thread, cx));
    settle(cx);
    let state = shell.read_with(cx, |s, _| s.window_state());
    let history = state.read_with(cx, |s, _| s.history().to_vec());
    state.update(cx, |s, cx| s.open_palette(cx));
    settle(cx);
    assert!(cx.cx.update(can_swipe_back));
    touch_drag(
        cx,
        1,
        &[
            (Started, 10., 600., 0),
            (Moved, 95., 600., 200),
            (Moved, 180., 600., 200),
            (Ended, 180., 600., 10),
        ],
    );
    settle(cx);
    assert!(!state.read_with(cx, |s, _| s.palette_open));
    assert_eq!(state.read_with(cx, |s, _| s.history().to_vec()), history);
    let depth = shell.read_with(cx, |s, cx| s.nav.read(cx).depth());
    assert!(cx.cx.update(handle_back));
    draw(cx);
    shell.read_with(cx, |s, cx| assert_eq!(s.nav.read(cx).depth(), depth - 1));
}

#[gpui::test]
fn image_viewer_takes_back_before_the_page_underneath(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, _host, cx) = mount_mobile(cx);
    cx.update(|w, cx| set_back_target(w.window_handle(), &shell, cx));
    shell.update(cx, |s, cx| s.go(Destination::Thread, cx));
    settle(cx);
    assert!(cx.cx.update(can_swipe_back));
    let depth = shell.read_with(cx, |s, cx| s.nav.read(cx).depth());
    cx.update(|w, cx| {
        crate::image_viewer::open(
            gpui::ImageSource::Custom(std::sync::Arc::new(|_, _| None)),
            "image.png",
            w,
            cx,
        )
    });
    draw(cx);
    assert!(!cx.cx.update(can_swipe_back));
    assert!(cx.cx.update(handle_back));
    settle(cx);
    assert!(!cx.update(|w, cx| crate::overlay::dialog_open(w, cx)));
    shell.read_with(cx, |s, cx| assert_eq!(s.nav.read(cx).depth(), depth));
    assert!(cx.cx.update(can_swipe_back));
}

#[gpui::test]
fn compact_touch_drag_away_from_edge_preserves_page(cx: &mut TestAppContext) {
    use gpui::TouchPhase::{Ended, Moved, Started};
    let _g = locale();
    let (shell, _host, cx) = mount_mobile(cx);
    shell.update(cx, |s, cx| s.go(Destination::Thread, cx));
    settle(cx);
    let before = history(&shell, cx);
    for (id, start_x, middle_x) in [(1, 60., 240.), (2, 60., 10.)] {
        touch_drag(
            cx,
            10 + id,
            &[
                (Started, 10., 300., 0),
                (Moved, 25., 300., 10),
                (Ended, 25., 300., 10),
            ],
        );
        touch_drag(
            cx,
            id,
            &[
                (Started, start_x, 300., 0),
                (Moved, middle_x, 300., 50),
                (Moved, 280., 300., 50),
                (Ended, 280., 300., 10),
            ],
        );
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.window_state.read(cx).history(), before);
            assert_eq!(s.nav.read(cx).depth(), before.len());
        });
    }
}

fn wait_baseline(
    store: &Entity<WorkspaceStore>,
    driver: &mut crate::store::tests::LocalHostDriver,
    id: &str,
    cx: &mut VisualTestContext,
) {
    driver.wait_until(cx, "selected thread baseline", |cx| {
        store.read_with(cx, |s, cx| {
            s.baseline_ready() && !s.threads_loading() && !s.chat_loading_for(Some(id), cx)
        })
    });
}

#[gpui::test]
fn the_model_pickers_search_has_the_keyboard_on_a_desktop(cx: &mut TestAppContext) {
    let _g = locale();
    let (mut local, cx) = mount_local_host("model-picker-focus", cx, None, |root, disk| {
        let proj = tcode_core::project::Project::from_root(root.join("project"));
        let mut meta = tcode_core::project::SessionMeta::new(
            agent::ProviderKind::Codex,
            proj.root.clone(),
            None,
        );
        meta.id = "first".into();
        meta.project_id = Some(proj.id.clone());
        disk.upsert_project(&proj).unwrap();
        disk.upsert_meta(&meta).unwrap();
        disk.save_models(
            agent::ProviderKind::Codex,
            &[agent::ModelSpec {
                id: "listed-model".into(),
                display_name: "Listed model".into(),
                is_default: true,
                options: Vec::new(),
                hears: false,
            }],
        )
        .unwrap();
    });
    let (shell, store) = (local.shell.clone(), local.store.clone());
    cx.update(|w, cx| set_back_target(w.window_handle(), &shell, cx));
    store_show(&store, "first", cx);
    wait_baseline(&store, &mut local.driver, "first", cx);

    for (mobile, width) in [(false, 1200.), (false, 393.), (true, 393.)] {
        if mobile {
            as_mobile(cx);
        }
        resize(cx, width);
        shell.update(cx, |s, cx| s.go(Destination::Thread, cx));
        settle(cx);
        if !mobile && width < 900. {
            assert_eq!(route(&shell, cx), Route::Chat);
            assert!(bound("sidebar-feature-hosts", cx));
            assert!(!bound("compact-threads-page", cx));
            click("toggle-sidebar", cx);
            settle(cx);
        }
        click("model-picker", cx);
        draw(cx);
        let compact = shell.read_with(cx, |s, cx| s.compact(cx));
        assert_eq!(
            bound("touch-picker-sheet", cx),
            compact,
            "mobile={mobile} width={width}: a compact window opens a sheet"
        );
        if !mobile {
            assert!(bound("model-fav-0", cx), "the picker lists the model");
            cx.simulate_input("zzz");
            settle(cx);
            assert!(
                !bound("model-fav-0", cx),
                "width={width}: off a phone the search raises the keyboard"
            );
            keys("backspace backspace backspace", cx);
        }
        keys("escape", cx);
        draw(cx);
        draw(cx);
        assert!(
            !bound("touch-picker-sheet", cx),
            "mobile={mobile} width={width}: Escape reaches the picker through its focus"
        );
    }
    local.shutdown(cx);
}

#[gpui::test]
fn thread_shortcuts_follow_list_order_and_leave_model_picker_numbers_alone(
    cx: &mut TestAppContext,
) {
    let _g = locale();
    let (mut local, cx) = mount_local_host("thread-shortcuts", cx, None, |root, disk| {
        let proj = tcode_core::project::Project::from_root(root.join("project"));
        disk.upsert_project(&proj).unwrap();
        for (id, updated_at) in [("third", 10), ("first", 30), ("second", 20)] {
            let mut meta = tcode_core::project::SessionMeta::new(
                agent::ProviderKind::Codex,
                proj.root.clone(),
                None,
            );
            meta.id = id.into();
            meta.project_id = Some(proj.id.clone());
            meta.updated_at = updated_at;
            disk.upsert_meta(&meta).unwrap();
        }
    });
    let (shell, store) = (local.shell.clone(), local.store.clone());
    cx.update(|_, cx| crate::shortcut::init(cx));
    cx.update(|w, cx| set_back_target(w.window_handle(), &shell, cx));
    store_show(&store, "first", cx);
    wait_baseline(&store, &mut local.driver, "first", cx);
    resize(cx, 1200.);
    draw(cx);

    let [first_key, second_key, out_of_range_key] = if cfg!(target_os = "macos") {
        ["cmd-1", "cmd-2", "cmd-9"]
    } else {
        ["ctrl-1", "ctrl-2", "ctrl-9"]
    };
    click("model-picker", cx);
    keys(second_key, cx);
    draw(cx);
    assert_eq!(
        page_id(&shell, cx).as_deref(),
        Some("first"),
        "model picker must keep number keys"
    );
    keys("escape", cx);
    draw(cx);

    for (seq, expected) in [
        (second_key, "second"),
        ("ctrl-tab", "third"),
        ("ctrl-tab", "first"),
        ("ctrl-shift-tab", "third"),
        (out_of_range_key, "third"),
        (first_key, "first"),
    ] {
        keys(seq, cx);
        wait_baseline(&store, &mut local.driver, expected, cx);
        assert_eq!(page_id(&shell, cx).as_deref(), Some(expected), "{seq}");
    }
    cx.update(|w, cx| w.blur(cx));
    draw(cx);
    keys(second_key, cx);
    assert_eq!(
        page_id(&shell, cx).as_deref(),
        Some("second"),
        "shortcuts work without a focused input"
    );
    shell.update(cx, |s, cx| s.go(Destination::Settings, cx));
    draw(cx);
    keys(first_key, cx);
    assert_eq!(dest(&shell, cx), Destination::Thread);
    resize(cx, 1200.);
    draw(cx);
    let row = bounds("sidebar-thread-second", cx);
    let settle_at = gpui::point(row.right() - px(18.), row.top() + px(14.));
    cx.simulate_mouse_move(settle_at, None, Default::default());
    tap(settle_at, cx);
    local
        .driver
        .wait_until(cx, "thread settlement update", |cx| {
            store.read_with(cx, |s, _| {
                s.sidebar_sessions()
                    .iter()
                    .any(|m| m.id == "second" && m.is_settled())
            })
        });
    draw(cx);
    assert!(cx.update(|w, cx| w.has_notification::<crate::sidebar::ThreadUndo>(cx)));
    let undo_key = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    click("composer-card", cx);
    keys("x", cx);
    draw(cx);
    keys(undo_key, cx);
    draw(cx);
    assert!(store.read_with(cx, |s, _| {
        s.sidebar_sessions()
            .iter()
            .any(|m| m.id == "second" && m.is_settled())
    }));
    cx.update(|w, cx| w.blur(cx));
    draw(cx);
    keys(undo_key, cx);
    local
        .driver
        .wait_until(cx, "thread settlement update", |cx| {
            store.read_with(cx, |s, _| {
                s.sidebar_sessions()
                    .iter()
                    .any(|m| m.id == "second" && !m.is_settled())
            })
        });
    assert!(!cx.update(|w, cx| w.has_notification::<crate::sidebar::ThreadUndo>(cx)));
    local.shutdown(cx);
}

#[gpui::test]
fn a_link_to_a_thread_settled_long_ago_opens_it(cx: &mut TestAppContext) {
    let _g = locale();
    let (mut local, cx) = mount_local_host("settled-link", cx, None, |root, disk| {
        let proj = tcode_core::project::Project::from_root(root.join("project"));
        disk.upsert_project(&proj).unwrap();
        for (id, settled_at) in [("active", None), ("settled", Some(1))] {
            let mut meta = tcode_core::project::SessionMeta::new(
                agent::ProviderKind::Codex,
                proj.root.clone(),
                None,
            );
            meta.id = id.into();
            meta.project_id = Some(proj.id.clone());
            meta.settled_at = settled_at;
            disk.upsert_meta(&meta).unwrap();
        }
    });
    let (shell, store) = (local.shell.clone(), local.store.clone());
    store_show(&store, "active", cx);
    wait_baseline(&store, &mut local.driver, "active", cx);

    cx.update(|window, cx| {
        window.dispatch_action(
            Box::new(crate::markdown::OpenThreadAnchor {
                thread_id: "settled".into(),
                position: None,
            }),
            cx,
        )
    });
    local.driver.wait_until(cx, "the linked thread", |cx| {
        shell.read_with(cx, |s, cx| s.page_thread(cx).map(|t| t.session_id))
            == Some("settled".into())
    });
    local.shutdown(cx);
}

#[gpui::test]
fn a_tablet_turning_compact_keeps_its_thread_draft_link_and_split_width(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount(cx);
    as_mobile(cx);
    host.send([ev_index(Vec::new(), Vec::new())]);
    cx.run_until_parked();
    deliver_thread(&shell, &host, "thread-1", false, cx);

    resize(cx, 1024.);
    shell.read_with(cx, |s, cx| {
        assert!(!s.compact(cx), "1024px is the wide split")
    });
    draw(cx);
    draw(cx);
    let (from, to, none) = (
        gpui::point(px(SIDEBAR_WIDTH), px(400.)),
        gpui::point(px(300.), px(400.)),
        gpui::Modifiers::default(),
    );
    cx.simulate_mouse_down(from, MouseButton::Left, none);
    for step in [from + gpui::point(px(5.), px(0.)), to] {
        cx.simulate_mouse_move(step, Some(MouseButton::Left), none);
        draw(cx);
    }
    cx.simulate_mouse_up(to, MouseButton::Left, none);
    draw(cx);
    shell.read_with(cx, |s, cx| {
        let a = s.column.as_ref().unwrap();
        assert_eq!(a.split.read(cx).sizes()[0], px(300.));
        assert_eq!(a.sidebar_width.get(), px(300.));
    });
    let tap_composer = |cx: &mut VisualTestContext| {
        let card = bounds("composer-card", cx);
        tap(gpui::point(card.center().x, card.top() + px(24.)), cx);
    };
    tap_composer(cx);
    cx.simulate_input("half a thought");
    draw(cx);
    let _ = sent(&host);

    resize(cx, 899.);
    shell.read_with(cx, |s, cx| {
        assert!(s.compact(cx), "899px is compact");
        assert_eq!(
            s.destination(cx),
            Destination::Thread,
            "a selected thread is the compact destination"
        );
    });
    assert_eq!(page_id(&shell, cx), Some("thread-1".into()));
    assert!(
        bound("composer-settings-drawer", cx),
        "the composer followed the layout: a compact one carries the settings drawer"
    );
    for p in sent(&host) {
        assert!(
            !matches!(
                p,
                ClientPayload::Command(Command::ShutdownAllAndFlush)
                    | ClientPayload::Subscribe(tcode_protocol::Subscription {
                        topic: Topic::Index,
                        ..
                    })
            ),
            "resizing must not detach or reconnect: {p:?}"
        );
    }
    tap_composer(cx);
    keys("enter", cx);
    draw(cx);
    assert_eq!(
        turns_sent(&host),
        [("thread-1".to_owned(), "half a thought".to_owned())],
        "the draft survives"
    );

    resize(cx, 1024.);
    draw(cx);
    draw(cx);
    shell.read_with(cx, |s, cx| {
        assert!(!s.compact(cx));
        assert_eq!(
            s.column
                .as_ref()
                .expect("attached")
                .split
                .read(cx)
                .sizes()
                .first()
                .copied(),
            Some(px(300.)),
            "the wide split comes back at the width it was left at"
        );
    });
}

#[cfg(preview_backend)]
#[gpui::test]
fn compact_preview_release_and_navigation(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, _, cx) = mount_restored(cx, &["hosts", "threads", "thread"], true);
    let store = store_of(&shell, cx);
    restore_index(&shell, &host, true, cx);
    restore_status(&shell, &host, cx);
    await_restore_update(&shell, cx, |s, cx| {
        s.preview_key_for("thread-a", cx).is_some()
    });
    cx.simulate_resize(size(px(393.), px(852.)));
    draw(cx);
    let state = shell.read_with(cx, |s, _| s.window_state());
    let page_pane = shell.read_with(cx, |s, _| s.column.as_ref().unwrap().current_pane.clone());
    let key = store.read_with(cx, |s, cx| s.preview_key_for("thread-a", cx).unwrap());
    store.update(cx, |s, cx| {
        s.toggle_tab_panel_for("thread-a", tcode_core::ui::RightTab::Preview, cx)
    });
    render_preview_here(&host, "thread-a", cx);
    store.update(cx, |s, cx| {
        s.set_preview_url(&key, "https://example.com/".into(), cx)
    });
    state.update(cx, |s, cx| s.go(Destination::Panel, cx));
    draw(cx);
    assert!(back_consumed(&shell, cx));
    assert_eq!(
        store.read_with(cx, |s, _| s.preview_url(&key)).as_deref(),
        Some("https://example.com/")
    );
    state.update(cx, |s, cx| s.go(Destination::Panel, cx));
    draw(cx);
    cx.update(|w, cx| {
        let preview = page_pane.update(cx, |p, cx| p.drawer_preview(w, cx));
        preview.update(cx, |p, cx| {
            p.on_preview_action(&crate::preview_panel::PreviewAction::Close, w, cx)
        });
    });
    draw(cx);
    assert_eq!(store.read_with(cx, |s, _| s.preview_url(&key)), None);
    assert_eq!(
        state.read_with(cx, |s, _| s.destination()),
        Destination::Panel
    );
    store.update(cx, |s, cx| {
        s.set_preview_url(&key, "https://example.com/again".into(), cx)
    });
    assert!(back_consumed(&shell, cx));
    assert!(back_consumed(&shell, cx));
    assert_eq!(
        state.read_with(cx, |s, _| s.destination()),
        Destination::Threads
    );
    assert_eq!(store.read_with(cx, |s, _| s.preview_url(&key)), None);
}

#[gpui::test]
fn back_unwinds_overlays_then_the_history_and_stops_at_the_root(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, _host, cx) = mount_mobile(cx);
    show(&shell, "thread-1", cx);
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.destination(cx), Destination::Thread)
    });
    let window_state = shell.read_with(cx, |s, _| s.window_state());
    window_state.update(cx, |s, cx| s.open_palette(cx));
    assert!(back_consumed(&shell, cx), "back closes the overlay");
    shell.read_with(cx, |s, cx| {
        assert!(!s.window_state.read(cx).palette_open);
        assert_eq!(s.destination(cx), Destination::Thread, "and nothing else");
    });

    assert!(back_consumed(&shell, cx));
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.destination(cx), Destination::Threads);
        assert!(s.column.is_some(), "still attached");
    });
    assert!(
        !back_consumed(&shell, cx),
        "the root belongs to the platform"
    );

    window_state.update(cx, |s, cx| {
        s.go(Destination::Hosts, cx);
        s.go(Destination::Pair, cx);
    });
    draw(cx);
    assert!(back_consumed(&shell, cx));
    assert_eq!(dest(&shell, cx), Destination::Hosts);
    assert!(back_consumed(&shell, cx));
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.destination(cx), Destination::Threads);
        assert!(
            s.column.is_some(),
            "walking back from the hosts list is not a decision to leave the host"
        );
    });
    assert!(
        !back_consumed(&shell, cx),
        "the root belongs to the platform"
    );

    window_state.update(cx, |s, cx| s.open_settings(cx));
    settle(cx);
    assert!(bound("settings-machine-caption", cx));
    assert!(!bound("settings-host-selector", cx));
    click("settings-nav-general", cx);
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.destination(cx), Destination::SettingsSection)
    });
    assert!(back_consumed(&shell, cx));
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.destination(cx), Destination::Settings)
    });
    assert!(back_consumed(&shell, cx));
    shell.read_with(cx, |s, cx| {
        assert_eq!(
            s.destination(cx),
            Destination::Threads,
            "settings returns to the page it was opened from"
        )
    });
}

#[gpui::test]
fn the_wide_pair_page_goes_back_to_machines(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, _host, cx) = mount(cx);
    resize(cx, 1024.);
    ws_upd(&shell, cx, |s, cx| s.go(Destination::Hosts, cx));
    draw(cx);
    assert!(!bound("hosts-back", cx), "Machines is a root");
    click("hosts-pair", cx);
    cx.simulate_input("not an invitation");
    draw(cx);
    assert!(
        bound("hosts-pair-error", cx),
        "the paste page flags what is not an invitation"
    );
    settle(cx);
    click("hosts-back", cx);
    settle(cx);
    assert_eq!(dest(&shell, cx), Destination::Hosts);
    assert!(bound("hosts-route", cx));
    assert!(
        !bound("hosts-pair-error", cx),
        "the error does not follow the user back to Machines"
    );
}

#[gpui::test]
fn wide_hosts_route_keeps_its_sidebar_until_a_thread_selection(cx: &mut TestAppContext) {
    let _g = locale();
    reduce_motion(cx);
    let (shell, _host, cx) = mount(cx);
    resize(cx, 1024.);
    draw(cx);
    for thread in ["thread-1", "thread-2"] {
        let feature = bounds("sidebar-feature-hosts", cx);
        let none = gpui::Modifiers::default();
        cx.simulate_mouse_down(feature.center(), gpui::MouseButton::Left, none);
        cx.simulate_mouse_up(feature.center(), gpui::MouseButton::Left, none);
        draw(cx);
        assert!(bound("hosts-route", cx));
        assert!(bound("sidebar-feature-hosts", cx));
        assert_eq!(route(&shell, cx), Route::Hosts);

        store_of(&shell, cx).update(cx, |s, cx| s.show_thread(thread.into(), cx));
        settle(cx);
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.window_state.read(cx).route(), Route::Chat)
        });
        assert!(
            !bound("hosts-route", cx),
            "the chat content replaces Machines as soon as the store selection changes"
        );
        assert_eq!(
            history(&shell, cx),
            vec![Destination::Threads, Destination::Thread]
        );
    }
    let state = shell.read_with(cx, |s, _| s.window_state());
    state.update(cx, |s, cx| s.go(Destination::Hosts, cx));
    draw(cx);
    assert!(back_consumed(&shell, cx));
    settle(cx);
    assert_eq!(state.read_with(cx, |s, _| s.route()), Route::Chat);
    assert!(!back_consumed(&shell, cx));

    for pairing in [false, true] {
        tap_settle(bounds("sidebar-feature-hosts", cx).center(), cx);
        assert_eq!(state.read_with(cx, |s, _| s.route()), Route::Hosts);
        if pairing {
            state.update(cx, |s, cx| s.go(Destination::Pair, cx));
            draw(cx);
        }
        tap_settle(bounds("sidebar-feature-hosts", cx).center(), cx);
        assert_eq!(
            state.read_with(cx, |s, _| s.history().to_vec()),
            vec![Destination::Threads, Destination::Thread],
            "pairing: {pairing}"
        );
        assert!(!bound("hosts-route", cx));
    }
}

#[gpui::test]
fn the_first_host_and_the_last_replace_what_the_window_showed(cx: &mut TestAppContext) {
    let _g = locale();
    let studio = saved_machine("studio", false);
    let (shell, _hosts, _client, cx) = mount_workspace(
        cx,
        vec![studio.clone()],
        tcode_client::host::ClientPreferences {
            workspace: Some(Default::default()),
            ..Default::default()
        },
        1024.,
    );
    settle(cx);
    assert!(bound("no-hosts", cx));
    cx.update(|w, cx| {
        shell.update(cx, |s, cx| {
            s.open_host(AttachmentTarget::Remote(Box::new(studio)), w, cx)
        })
    });
    settle(cx);
    assert!(bound("chat-route", cx), "the workspace");
    assert!(!bound("no-hosts", cx));
    cx.update(|w, cx| shell.update(cx, |s, cx| s.leave_host(&remote("studio"), w, cx)));
    settle(cx);
    assert!(bound("no-hosts", cx), "the empty threads");
    assert!(!bound("chat-route", cx));
}

#[gpui::test]
fn the_wide_settings_route_replaces_the_sidebar_with_its_own_rail(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, _host, cx) = mount(cx);
    resize(cx, 1024.);
    let window_state = shell.read_with(cx, |s, _| s.window_state());
    window_state.update(cx, |s, cx| s.open_settings(cx));
    settle(cx);
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.window_state.read(cx).route(), Route::Settings)
    });
    assert!(bound("settings-route", cx), "settings fills the window");
    assert!(
        !bound("sidebar-feature-hosts", cx),
        "and the workspace sidebar is not beside it"
    );
    assert!(
        bound("settings-device-caption", cx),
        "the rail carries the settings group captions instead"
    );
    assert!(
        bound("settings-nav-threads", cx),
        "thread settings are a rail page of their own, as on a phone"
    );
    click("settings-nav-general", cx);
    assert!(back_consumed(&shell, cx));
    assert_eq!(window_state.read_with(cx, |s, _| s.route()), Route::Chat);
    assert!(bound("sidebar-feature-hosts", cx));
    assert!(!back_consumed(&shell, cx));
}

#[gpui::test]
fn a_hosts_visit_keeps_the_link_and_returns_to_the_thread(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount_mobile(cx);
    show(&shell, "thread-1", cx);
    let _ = sent(&host);
    ws_upd(&shell, cx, |s, cx| s.go(Destination::Hosts, cx));
    draw(cx);
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.destination(cx), Destination::Hosts);
        assert!(s.column.is_some(), "the visit keeps the attachment");
    });
    for p in sent(&host) {
        assert!(
            !matches!(
                p,
                ClientPayload::Command(Command::ShutdownAllAndFlush)
                    | ClientPayload::Subscribe(tcode_protocol::Subscription {
                        topic: Topic::Index,
                        ..
                    })
            ),
            "visiting hosts must not detach or reconnect: {p:?}"
        );
    }
    assert!(back_consumed(&shell, cx));
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.destination(cx), Destination::Thread);
        assert_eq!(
            s.page_thread(cx).map(|t| t.session_id),
            Some("thread-1".into())
        );
    });
}

#[gpui::test]
fn switching_language_retitles_the_window(cx: &mut TestAppContext) {
    let _g = locale();
    crate::settings::apply_locale(Some(crate::LANGUAGE_SIMPLIFIED_CHINESE));
    let (shell, host, cx) = mount(cx);
    let mut status = session_status("draft-1", std::path::Path::new("/tmp/tcode-title"));
    status.draft = true;
    host.send([ev_status(status)]);
    show(&shell, "draft-1", cx);
    cx.run_until_parked();
    cx.run_until_parked();
    crate::settings::assert_follows_language_switch(cx, "chat.new_thread", |cx| {
        cx.window_title().expect("the shell titles its window")
    });
}

#[gpui::test]
fn a_collapsed_sidebar_stays_available_through_its_interactions(cx: &mut TestAppContext) {
    let _g = locale();
    let (_shell, _host, cx) = mount_panes(cx);
    let none = gpui::Modifiers::default();
    let edge = gpui::point(px(4.), px(400.));
    let overlay = |cx: &mut VisualTestContext| cx.debug_bounds("sidebar-hover-overlay");

    cx.simulate_mouse_move(edge, None, none);
    settle(cx);
    assert_eq!(overlay(cx), None, "the sidebar is in its column");

    cx.simulate_mouse_move(gpui::point(px(1000.), px(400.)), None, none);
    cx.update(|_, cx| crate::device::DevicePreferences::toggle_sidebar_collapsed(cx));
    settle(cx);
    assert_eq!(overlay(cx), None);

    cx.simulate_mouse_move(edge, None, none);
    settle(cx);
    let shown = overlay(cx).expect("the edge brings the sidebar in");
    cx.simulate_mouse_move(shown.center(), None, none);
    settle(cx);
    assert!(overlay(cx).is_some(), "it stays while the pointer is on it");

    cx.simulate_event(gpui::ScrollEvent {
        position: shown.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-30.))),
        ..Default::default()
    });
    settle(cx);
    assert!(
        overlay(cx).is_some(),
        "scrolling keeps the sidebar available"
    );

    keys("tab", cx);
    settle(cx);
    assert!(
        overlay(cx).is_some(),
        "keyboard navigation keeps the sidebar available"
    );
    let row = bounds("sidebar-thread-thread-1", cx);
    cx.simulate_mouse_move(row.center(), None, none);
    cx.simulate_mouse_down(row.center(), MouseButton::Left, none);
    let outside = gpui::point(shown.right() + px(200.), px(400.));
    cx.simulate_mouse_move(outside, Some(MouseButton::Left), none);
    settle(cx);
    assert!(
        overlay(cx).is_some(),
        "the sidebar owns its drag until release"
    );
    cx.simulate_mouse_up(outside, MouseButton::Left, none);
    settle(cx);
    assert_eq!(overlay(cx), None, "releasing outside ends the interaction");
    cx.simulate_mouse_move(edge, None, none);
    settle(cx);

    cx.simulate_mouse_move(gpui::point(shown.right() + px(200.), px(400.)), None, none);
    settle(cx);
    assert_eq!(overlay(cx), None, "it goes once the pointer leaves it");

    cx.simulate_mouse_move(edge, None, none);
    settle(cx);
    let row = cx.debug_bounds("sidebar-thread-thread-1").unwrap();
    cx.simulate_mouse_down(row.center(), MouseButton::Right, none);
    cx.simulate_mouse_up(row.center(), MouseButton::Right, none);
    settle(cx);
    assert!(bound("tcode-popup-menu", cx), "the thread menu opens");
    cx.simulate_mouse_move(outside, None, none);
    settle(cx);
    assert!(overlay(cx).is_some(), "the sidebar owns its focused menu");
    keys("escape", cx);
    settle(cx);
    assert_eq!(
        overlay(cx),
        None,
        "dismissing the menu outside releases the sidebar"
    );
    cx.simulate_event(gpui::FileDropEvent::Entered {
        position: edge,
        paths: gpui::ExternalPaths(vec![std::path::PathBuf::from("/tmp/sidebar-drag.txt")].into()),
    });
    settle(cx);
    assert!(
        overlay(cx).is_some(),
        "dragging to the edge opens the sidebar"
    );
    cx.simulate_event(gpui::FileDropEvent::Exited);
    settle(cx);
    assert_eq!(overlay(cx), None, "leaving the window releases the sidebar");
}

#[gpui::test]
fn clicking_the_rename_field_keeps_editing_and_leaves_the_shown_thread(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let row = bounds("sidebar-thread-thread-2", cx).center();
    let none = gpui::Modifiers::default();
    cx.simulate_mouse_down(row, MouseButton::Right, none);
    cx.simulate_mouse_up(row, MouseButton::Right, none);
    settle(cx);
    click_settle("menu-item-2", cx);
    cx.simulate_input("Renamed");
    settle(cx);

    tap_settle(row, cx);
    assert_eq!(pane_threads(&shell, cx), [Some("thread-1".to_owned())]);

    keys("enter", cx);
    draw(cx);
    let renames: Vec<_> = sent(&host)
        .into_iter()
        .filter_map(|payload| match payload {
            ClientPayload::Command(Command::RenameSession { session_id, title }) => {
                Some((session_id, title))
            }
            _ => None,
        })
        .collect();
    assert_eq!(renames, [("thread-2".to_owned(), "Renamed".to_owned())]);
}

fn cut_off_meta(id: &str, continues_on_restart: bool) -> tcode_core::project::SessionMeta {
    tcode_core::project::SessionMeta {
        cut_off: Some(tcode_core::project::CutOff {
            at: 1,
            cause: tcode_core::project::CutOffCause::Quit,
            waiting: None,
            background_only: false,
            unsent: false,
            continues_natively: false,
            continues_on_restart,
        }),
        ..codex_meta("/project", id, 1)
    }
}

#[gpui::test]
fn a_closed_restore_prompt_returns_only_for_another_cut_off_thread(cx: &mut TestAppContext) {
    let _g = locale();
    let (_shell, host, cx) = mount(cx);
    let cut_off = |id: &str| cut_off_meta(id, false);
    let prompt = |cx: &mut VisualTestContext| {
        settle(cx);
        cx.update(|window, cx| {
            window.has_notification1::<crate::cut_off::CutOffNotice>(
                crate::store::HostKey::Local.name().to_string(),
                cx,
            )
        })
    };
    host.send([ev_index(vec![cut_off("first")], Vec::new())]);
    assert!(prompt(cx));
    cx.update(|window, cx| {
        window.remove_notification1::<crate::cut_off::CutOffNotice>(
            crate::store::HostKey::Local.name().to_string(),
            cx,
        )
    });
    host.send([ev_index(vec![cut_off("first")], Vec::new())]);
    assert!(!prompt(cx), "the same threads do not bring it back");
    host.send([ev_index(
        vec![cut_off("first"), cut_off("second")],
        Vec::new(),
    )]);
    assert!(prompt(cx));
}

#[gpui::test]
fn the_restore_prompt_does_not_offer_a_thread_the_host_promised_to_continue_itself(
    cx: &mut TestAppContext,
) {
    let _g = locale();
    let (_shell, host, cx) = mount(cx);
    host.send([ev_index(
        vec![
            cut_off_meta("promised", true),
            cut_off_meta("unpromised", false),
        ],
        Vec::new(),
    )]);
    settle(cx);
    click_settle("cut-off-restore", cx);
    let restored: Vec<_> = sent(&host)
        .into_iter()
        .filter_map(|payload| match payload {
            ClientPayload::Command(Command::RestoreCutOff { session_ids }) => Some(session_ids),
            _ => None,
        })
        .collect();
    assert_eq!(restored, [["unpromised".to_owned()]]);
}

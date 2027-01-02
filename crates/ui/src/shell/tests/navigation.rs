use super::*;

fn mount_mobile(cx: &mut Driver) -> (Model<AppShell>, MountedShell, &mut Driver) {
    let (shell, host, cx) = mount(cx);
    as_mobile(cx);
    resize(cx, 393.);
    (shell, host, cx)
}

fn back_consumed(shell: &Model<AppShell>, cx: &mut Driver) -> bool {
    let consumed = cx.update(|window, cx| shell.update(cx, |shell, cx| shell.back(window, cx)));
    draw(cx);
    consumed
}

#[test]
fn header_controls_activate_after_pointer_jitter_without_dragging() {
    let cx = &mut crate::test_frames::Driver::new();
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
            .bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"))
            .center();
        let end = start + fuju::Point::new(1., 1.);
        let none = fuju::Modifiers::default();
        cx.press(start, PointerButton::Primary, none);
        cx.move_to(end, none);
        cx.release(end, PointerButton::Primary, none);
        state.read_with(cx, |s, cx| {
            if width >= 900. {
                assert!(crate::device::DevicePreferences::sidebar_collapsed(cx));
            } else {
                assert!(s.palette_open);
            }
        });
    }
}

#[test]
fn the_compact_palette_opens_from_threads_and_thread_and_back_takes_the_keyboard_first() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, _host, cx) = mount_mobile(cx);
    cx.resize(fuju::Size::new(393., 852.));
    settle(cx);
    let state = shell.read_with(cx, |s, _| s.window_state());
    for selector in ["compact-search", "compact-open-palette"] {
        let button = bounds(selector, cx);
        tap(button.center(), cx);
        assert!(state.read_with(cx, |s, _| s.palette_open));
        let history = state.read_with(cx, |s, _| s.history().to_vec());
        tap(fuju::Point::new(30., 26.), cx);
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
            fuju::Edges {
                top: 47.,
                bottom: 400.,
                ..Default::default()
            },
        );
        settle(cx);
        assert!(back_consumed(&shell, cx));
        assert!(
            state.read_with(cx, |s, _| s.palette_open),
            "Back dismisses the keyboard first"
        );
        crate::test_frames::occlude(cx, fuju::Edges::default());
        assert!(back_consumed(&shell, cx));
        assert!(!state.read_with(cx, |s, _| s.palette_open));
        state.update(cx, |s, cx| s.go(Destination::Thread, cx));
        settle(cx);
    }
}

#[test]
fn an_edge_swipe_closes_a_sheet_before_navigating_underneath() {
    let cx = &mut crate::test_frames::Driver::new();
    use fuju::Touch::{End, Move, Start};
    let _g = locale();
    let (shell, _host, cx) = mount_mobile(cx);
    while back_consumed(&shell, cx) {}
    assert!(!cx.update(can_swipe_back));
    shell.update(cx, |s, cx| s.go(Destination::Thread, cx));
    settle(cx);
    let state = shell.read_with(cx, |s, _| s.window_state());
    let history = state.read_with(cx, |s, _| s.history().to_vec());
    state.update(cx, |s, cx| s.open_palette(cx));
    settle(cx);
    assert!(cx.update(can_swipe_back));
    touch_drag(
        cx,
        1,
        &[
            (Start, 10., 600., 0),
            (Move, 95., 600., 200),
            (Move, 180., 600., 200),
            (End, 180., 600., 10),
        ],
    );
    settle(cx);
    assert!(!state.read_with(cx, |s, _| s.palette_open));
    assert_eq!(state.read_with(cx, |s, _| s.history().to_vec()), history);
    let depth = shell.read_with(cx, |s, _cx| s.pages.len());
    assert!(cx.update(handle_back));
    draw(cx);
    shell.read_with(cx, |s, _cx| assert_eq!(s.pages.len(), depth - 1));
}

#[test]
fn image_viewer_takes_back_before_the_page_underneath() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, _host, cx) = mount_mobile(cx);
    shell.update(cx, |s, cx| s.go(Destination::Thread, cx));
    settle(cx);
    assert!(cx.update(can_swipe_back));
    let depth = shell.read_with(cx, |s, _cx| s.pages.len());
    cx.update(|w, cx| {
        crate::image_viewer::open(
            crate::scene::PictureSource::new(|_, _| None),
            "image.png",
            w,
            cx,
        )
    });
    draw(cx);
    assert!(!cx.update(can_swipe_back));
    assert!(cx.update(handle_back));
    settle(cx);
    assert!(!cx.update(|w, cx| crate::overlay::dialog_open(w, cx)));
    shell.read_with(cx, |s, _cx| assert_eq!(s.pages.len(), depth));
    assert!(cx.update(can_swipe_back));
}

#[test]
fn compact_touch_drag_away_from_edge_preserves_page() {
    let cx = &mut crate::test_frames::Driver::new();
    use fuju::Touch::{End, Move, Start};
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
                (Start, 10., 300., 0),
                (Move, 25., 300., 10),
                (End, 25., 300., 10),
            ],
        );
        touch_drag(
            cx,
            id,
            &[
                (Start, start_x, 300., 0),
                (Move, middle_x, 300., 50),
                (Move, 280., 300., 50),
                (End, 280., 300., 10),
            ],
        );
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.window_state.read(cx).history(), before);
            assert_eq!(s.pages.len(), before.len());
        });
    }
}

fn wait_baseline(
    store: &Model<WorkspaceStore>,
    driver: &mut crate::store::tests::LocalHostDriver,
    id: &str,
    cx: &mut Driver,
) {
    driver.wait_until(cx, "selected thread baseline", |cx| {
        store.read_with(cx, |s, cx| {
            s.baseline_ready() && !s.threads_loading() && !s.chat_loading_for(Some(id), cx)
        })
    });
}

#[test]
fn the_model_pickers_search_has_the_keyboard_on_a_desktop() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    reduce_motion(cx);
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
            click_settle("toggle-sidebar", cx);
        }
        click_settle("model-picker", cx);
        assert_eq!(
            bound("touch-picker-sheet", cx),
            mobile,
            "only the phone opens a sheet at width {width}"
        );
        if !mobile {
            assert!(bound("model-fav-0", cx), "the picker lists the model");
            cx.type_text("zzz");
            settle(cx);
            assert!(
                !bound("model-fav-0", cx),
                "width={width}: off a phone the search raises the keyboard"
            );
            keys("backspace backspace backspace", cx);
            settle(cx);
            assert!(
                bound("model-fav-0", cx),
                "clearing search restores the model"
            );
        }
        keys("escape", cx);
        settle(cx);
        let picker = if mobile {
            "touch-picker-sheet"
        } else {
            "model-fav-0"
        };
        assert!(
            !bound(picker, cx),
            "Escape closes the picker at width {width} with mobile={mobile}"
        );
    }
    local.shutdown(cx);
}

#[test]
fn thread_shortcuts_follow_list_order_and_leave_model_picker_numbers_alone() {
    let cx = &mut crate::test_frames::Driver::new();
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
    click_settle("sidebar-settings", cx);
    assert!(bound("settings-route", cx));
    keys(first_key, cx);
    settle(cx);
    assert_eq!(dest(&shell, cx), Destination::Thread);
    assert_eq!(page_id(&shell, cx).as_deref(), Some("first"));
    let row = bounds("sidebar-thread-second", cx);
    let settle_at = fuju::Point::new(row.right() - 18., row.y + 14.);
    cx.move_to(settle_at, Default::default());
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
    tap_composer_field(cx);
    cx.type_text("x");
    draw(cx);
    keys(undo_key, cx);
    local.driver.round_trip(cx);
    assert!(cx.update(|w, cx| w.has_notification::<crate::sidebar::ThreadUndo>(cx)));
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

#[test]
fn a_link_to_a_thread_settled_long_ago_opens_it() {
    let cx = &mut crate::test_frames::Driver::new();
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

#[test]
fn a_tablet_turning_compact_keeps_its_thread_draft_link_and_split_width() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount(cx);
    as_mobile(cx);
    host.send([ev_index(Vec::new(), Vec::new())]);
    cx.flush();
    deliver_thread(&shell, &host, "thread-1", false, cx);

    resize(cx, 1024.);
    shell.read_with(cx, |s, cx| {
        assert!(!s.compact(cx), "1024px is the wide split")
    });
    draw(cx);
    draw(cx);
    let (from, to, none) = (
        fuju::Point::new(SIDEBAR_WIDTH, 400.),
        fuju::Point::new(300., 400.),
        fuju::Modifiers::default(),
    );
    cx.press(from, PointerButton::Primary, none);
    for step in [from + fuju::Point::new(5., 0.), to] {
        cx.move_to(step, none);
        draw(cx);
    }
    cx.release(to, PointerButton::Primary, none);
    draw(cx);
    shell.read_with(cx, |s, cx| {
        let a = s.column.as_ref().unwrap();
        assert_eq!(a.split.read(cx).sizes()[0], 300.);
        assert_eq!(a.sidebar_width.get(), 300.);
    });
    settle(cx);
    tap_composer_field(cx);
    cx.type_text("half a thought");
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
                ClientPayload::Subscribe(tcode_protocol::Subscription {
                    topic: Topic::Index,
                    ..
                })
            ),
            "resizing must not detach or reconnect: {p:?}"
        );
    }
    settle(cx);
    tap_composer_field(cx);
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
            Some(300.),
            "the wide split comes back at the width it was left at"
        );
    });
}

#[cfg(preview_backend)]
#[test]
fn compact_preview_release_and_navigation() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, _, cx) = mount_restored(cx, &["hosts", "threads", "thread"], true);
    let store = store_of(&shell, cx);
    restore_index(&shell, &host, true, cx);
    restore_status(&shell, &host, cx);
    host.send([
        ev_settings(Default::default()),
        ev_snap("thread-a", 0, Vec::new()),
    ]);
    await_loaded(&shell, "thread-a", cx);
    await_restore_update(&shell, cx, |s, cx| {
        s.preview_key_for("thread-a", cx).is_some()
    });
    cx.resize(fuju::Size::new(320., 852.));
    draw(cx);
    let state = shell.read_with(cx, |s, _| s.window_state());
    let page_pane = shell.read_with(cx, |s, _| s.column.as_ref().unwrap().current_pane.clone());
    let key = store.read_with(cx, |s, cx| s.preview_key_for("thread-a", cx).unwrap());
    state.update(cx, |s, cx| s.go(Destination::Panel, cx));
    settle(cx);
    shell.update(cx, |shell, cx| shell.show_panel("preview", cx));
    render_preview_here(&host, "thread-a", cx);
    settle(cx);
    let preview_tab = |cx: &crate::test_frames::Driver| {
        let tab = cx.bounds("compact-panel-preview").unwrap();
        let shown = cx
            .visible_bounds("compact-panel-preview")
            .expect("the selected panel tab is visible");
        assert!(
            (tab.width - shown.width).abs() < 0.5,
            "{tab:?} vs {shown:?}"
        );
        tab
    };
    let tab = preview_tab(cx);
    cx.wheel(tab.center(), fuju::Point::new(-500., 0.), None);
    settle(cx);
    assert!(cx.visible_bounds("compact-panel-terminal").is_some());
    cx.resize(fuju::Size::new(600., 320.));
    settle(cx);
    cx.resize(fuju::Size::new(320., 600.));
    settle(cx);
    preview_tab(cx);
    assert!(cx.access(&tr!("preview.url_placeholder"), fuju::AccessAction::Focus));
    cx.type_text("https://example.com/");
    assert!(cx.text_input().is_some());
    cx.keys("enter");
    draw(cx);
    assert!(cx.text_input().is_none());
    assert!(back_consumed(&shell, cx));
    assert_eq!(
        store.read_with(cx, |s, _| s.preview_url(&key)).as_deref(),
        Some("https://example.com/")
    );
    state.update(cx, |s, cx| s.go(Destination::Panel, cx));
    settle(cx);
    preview_tab(cx);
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

#[test]
fn back_unwinds_overlays_then_the_history_and_stops_at_the_root() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_mobile(cx);
    let rows = (1..=80)
        .map(|i| codex_meta("/project", &format!("thread-{i:02}"), 100 - i))
        .collect();
    host.send([
        ev_index(rows, vec![project("p", "Example", "/project", 1)]),
        ev_settings(Default::default()),
    ]);
    settle(cx);
    let label = tr!("sidebar.thread", title = "thread-01");
    let row = |cx: &mut Driver| {
        let nodes = cx.semantics();
        let mut ids = std::collections::HashSet::new();
        for node in &nodes {
            assert!(ids.insert(node.id), "duplicate accessible node {node:?}");
        }
        nodes
            .into_iter()
            .find(|n| n.clickable && n.name.starts_with(label.as_ref()))
            .expect("accessible thread row")
    };
    cx.set_scale(2.);
    settle(cx);
    let first = row(cx);
    cx.set_scale(1.);
    settle(cx);
    assert_eq!(row(cx).bounds, first.bounds);
    assert!(cx.access(&first.name, fuju::AccessAction::Click));
    settle(cx);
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
    settle(cx);
    let returned = row(cx);
    assert_eq!(returned.name, first.name);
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

#[test]
fn the_wide_pair_page_goes_back_to_machines() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, _host, cx) = mount(cx);
    resize(cx, 1024.);
    click_settle("sidebar-feature-hosts", cx);
    assert!(!bound("hosts-back", cx), "Machines is a root");
    click_settle("hosts-pair", cx);
    cx.type_text("not an invitation");
    settle(cx);
    assert!(
        bound("hosts-pair-error", cx),
        "the paste page flags what is not an invitation"
    );
    click_settle("hosts-back", cx);
    assert_eq!(dest(&shell, cx), Destination::Hosts);
    assert!(bound("hosts-route", cx));
    assert!(
        !bound("hosts-pair-error", cx),
        "the error does not follow the user back to Machines"
    );
    click_settle("hosts-pair", cx);
    click_settle("hosts-close", cx);
    assert!(!bound("hosts-route", cx));
    assert_eq!(route(&shell, cx), Route::Chat);
}

#[test]
fn the_hosts_backdrop_blocks_thread_clicks_but_a_thread_request_opens_chat() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let before = history(&shell, cx);
    click_settle("sidebar-feature-hosts", cx);
    assert!(bound("hosts-route", cx));
    assert!(bound("chat-route", cx));
    click_settle("sidebar-thread-thread-2", cx);
    assert!(!bound("hosts-route", cx));
    assert_eq!(page_id(&shell, cx).as_deref(), Some("thread-1"));
    assert_eq!(history(&shell, cx), before);

    click_settle("sidebar-feature-hosts", cx);
    assert!(bound("hosts-route", cx));
    show(&shell, "thread-2", cx);
    serve_and_load(&shell, &host, "thread-2", cx);
    assert!(!bound("hosts-route", cx));
    assert_eq!(page_id(&shell, cx).as_deref(), Some("thread-2"));
    assert_eq!(
        history(&shell, cx),
        [Destination::Threads, Destination::Thread]
    );
    assert!(!back_consumed(&shell, cx));
}

#[test]
fn wide_settings_keeps_chat_underneath_and_returns_the_keyboard() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    click_settle("sidebar-settings", cx);
    assert!(bound("settings-route", cx));
    assert!(bound("chat-route", cx));
    assert!(bound("sidebar-feature-hosts", cx));
    click_settle("settings-nav-general", cx);
    click_settle("settings-close", cx);
    assert!(!bound("settings-route", cx));
    assert_eq!(route(&shell, cx), Route::Chat);

    tap_composer_field(cx);
    cx.update(|_, cx| crate::shell::open_settings_section("threads", cx));
    settle(cx);
    assert!(bound("delete-confirm", cx), "the requested section opens");
    keys("escape", cx);
    settle(cx);
    assert!(!bound("settings-route", cx));
    assert_eq!(typed_reaches(&host, cx), ["thread-1"]);
    assert!(!back_consumed(&shell, cx));
}

#[test]
fn a_hosts_visit_keeps_the_link_and_returns_to_the_thread() {
    let cx = &mut crate::test_frames::Driver::new();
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
                ClientPayload::Subscribe(tcode_protocol::Subscription {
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

#[test]
fn switching_language_retitles_the_window() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    crate::settings::apply_locale(Some(crate::LANGUAGE_SIMPLIFIED_CHINESE));
    let (shell, host, cx) = mount(cx);
    let mut status = session_status("draft-1", std::path::Path::new("/tmp/tcode-title"));
    status.draft = true;
    host.send([ev_status(status)]);
    show(&shell, "draft-1", cx);
    cx.flush();
    crate::settings::assert_follows_language_switch(cx, "chat.new_thread", |cx| {
        cx.window_title().expect("the shell titles its window")
    });
}

#[test]
fn a_collapsed_sidebar_stays_available_through_its_interactions() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (_shell, _host, cx) = mount_panes(cx);
    let none = fuju::Modifiers::default();
    let edge = fuju::Point::new(4., 400.);
    let overlay = |cx: &mut Driver| cx.bounds("sidebar-hover-overlay");

    cx.move_to(edge, none);
    settle(cx);
    assert_eq!(overlay(cx), None, "the sidebar is in its column");

    cx.move_to(fuju::Point::new(1000., 400.), none);
    cx.update(|_, cx| crate::device::DevicePreferences::toggle_sidebar_collapsed(cx));
    settle(cx);
    assert_eq!(overlay(cx), None);

    cx.move_to(edge, none);
    settle(cx);
    let shown = overlay(cx).expect("the edge brings the sidebar in");
    cx.move_to(shown.center(), none);
    settle(cx);
    assert!(overlay(cx).is_some(), "it stays while the pointer is on it");

    cx.wheel(shown.center(), fuju::Point::new(0., 30.), None);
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
    cx.move_to(row.center(), none);
    cx.press(row.center(), PointerButton::Primary, none);
    let outside = fuju::Point::new(shown.right() + 200., 400.);
    cx.move_to(outside, none);
    settle(cx);
    assert!(
        overlay(cx).is_some(),
        "the sidebar owns its drag until release"
    );
    cx.release(outside, PointerButton::Primary, none);
    settle(cx);
    assert_eq!(overlay(cx), None, "releasing outside ends the interaction");
    cx.move_to(edge, none);
    settle(cx);

    cx.move_to(fuju::Point::new(shown.right() + 200., 400.), none);
    settle(cx);
    assert_eq!(overlay(cx), None, "it goes once the pointer leaves it");

    cx.move_to(edge, none);
    settle(cx);
    let row = cx.bounds("sidebar-thread-thread-1").unwrap();
    cx.press(row.center(), PointerButton::Secondary, none);
    cx.release(row.center(), PointerButton::Secondary, none);
    settle(cx);
    assert!(bound("tcode-popup-menu", cx), "the thread menu opens");
    cx.move_to(outside, none);
    settle(cx);
    assert!(overlay(cx).is_some(), "the sidebar owns its focused menu");
    keys("escape", cx);
    settle(cx);
    assert_eq!(
        overlay(cx),
        None,
        "dismissing the menu outside releases the sidebar"
    );
    cx.drag_files(
        edge,
        vec![std::path::PathBuf::from("/tmp/sidebar-drag.txt")],
    );
    settle(cx);
    assert!(
        overlay(cx).is_some(),
        "dragging to the edge opens the sidebar"
    );
    cx.cancel_drag();
    settle(cx);
    assert_eq!(overlay(cx), None, "leaving the window releases the sidebar");
}

#[test]
fn clicking_the_rename_field_keeps_editing_and_leaves_the_shown_thread() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (shell, host, cx) = mount_panes(cx);
    let row = bounds("sidebar-thread-thread-2", cx).center();
    let none = fuju::Modifiers::default();
    cx.press(row, PointerButton::Secondary, none);
    cx.release(row, PointerButton::Secondary, none);
    settle(cx);
    click_settle("menu-item-2", cx);
    cx.type_text("Renamed");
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

#[test]
fn a_closed_restore_prompt_returns_only_for_another_cut_off_thread() {
    let cx = &mut crate::test_frames::Driver::new();
    let _g = locale();
    let (_shell, host, cx) = mount(cx);
    let cut_off = |id: &str| cut_off_meta(id, false);
    let prompt = |cx: &mut Driver| {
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

#[test]
fn the_restore_prompt_does_not_offer_a_thread_the_host_promised_to_continue_itself() {
    let cx = &mut crate::test_frames::Driver::new();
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

#[test]
fn the_phone_home_title_chooses_the_scope_and_opens_the_machines_page() {
    let cx = &mut crate::test_frames::Driver::new();
    use crate::scope::{ChoiceKind, ScopeChoice, ScopeView};
    use tcode_client::host::WorkspaceScope;
    let _g = locale();
    let (shell, host, cx) = mount_mobile(cx);
    host.send([
        ev_index(Vec::new(), Vec::new()),
        ev_settings(Default::default()),
    ]);
    settle(cx);
    let choices: Vec<_> = ["home", "work"]
        .into_iter()
        .map(|id| ScopeChoice {
            scope: WorkspaceScope::Group {
                group_id: id.into(),
            },
            kind: ChoiceKind::Group,
            title: id.into(),
            machines: 2,
        })
        .collect();
    let offer = |choices: &[ScopeChoice], cx: &mut Driver| {
        shell.update(cx, |shell, cx| {
            shell.sidebar.update(cx, |sidebar, cx| {
                let view = ScopeView {
                    choices: choices.to_vec(),
                    selected: choices[0].scope.clone(),
                    strip: Vec::new(),
                    machine: None,
                    visible: vec![HostKey::Local],
                };
                sidebar.set_scope_view(view, cx)
            })
        });
        settle(cx);
    };
    offer(&choices[..1], cx);
    assert!(bound("compact-machines", cx) && !bound("sidebar-scope", cx));
    offer(&choices, cx);
    assert!(!bound("compact-machines", cx) && bound("sidebar-scope", cx));

    let requests = Rc::<RefCell<Vec<crate::remote::HostRequest>>>::default();
    let seen = requests.clone();
    cx.update(|_, cx| {
        cx.set_global(crate::remote::ClientAttachment::new(
            Rc::new(crate::test_client::TestHost::default()),
            true,
            move |request, _, _| seen.borrow_mut().push(request),
        ))
    });
    tap(bounds("sidebar-scope", cx).center(), cx);
    settle(cx);
    tap(bounds("menu-item-2", cx).center(), cx);
    assert_eq!(
        *requests.borrow(),
        [crate::remote::HostRequest::Scope(choices[1].scope.clone())]
    );
    settle(cx);
    tap(bounds("sidebar-scope", cx).center(), cx);
    settle(cx);
    tap(bounds("menu-item-4", cx).center(), cx);
    settle(cx);
    assert!(bound("hosts-page", cx));
}

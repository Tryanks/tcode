use crate::remote::HostRequest;
use crate::sidebar::row::{RowStatus, StatusKind};
use crate::test_client::{
    LiveHost, LocalHostDriver, ScratchDir, ScriptedHost, hosting_state, session_activity,
    space_info,
};
use crate::test_frames::{
    click, click_draw, draw, draw_settled, long_press, resize, resize_phone, tap, touch,
};

use super::*;
use agent::ProviderKind;
use gpui::{TestAppContext, VisualTestContext, size};
use std::path::PathBuf;
use tcode_core::project::Project;
use tcode_protocol::{
    ClientPayload, CommandResponse, HostingAction, IndexSnapshot, IndexSummary, Query,
    QueryResponse, ServerEvent, SpaceAction, Topic, decode_client_line, encode_line,
};
use tcode_runtime::pipe::HostServices;

fn english_locale(cx: &mut TestAppContext) -> crate::settings::TestLocaleGuard {
    let guard = crate::settings::TestLocaleGuard::acquire();
    crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
    cx.update(|cx| cx.set_reduce_motion(true));
    guard
}

fn proj(id: &str, quick_chat: bool) -> Project {
    let mut project = Project::from_root(PathBuf::from(format!("/{id}")));
    project.id = id.into();
    project.quick_chat = quick_chat;
    project
}

fn thread_meta(
    id: &str,
    project_id: &str,
    updated_at: u64,
    settled_at: Option<u64>,
) -> SessionMeta {
    let mut meta = session(id, None);
    meta.project_id = Some(project_id.into());
    meta.created_at = updated_at;
    meta.updated_at = updated_at;
    meta.settled_at = settled_at;
    meta
}

fn pinned_meta(id: &str, project_id: &str, created: u64, key: Option<&str>) -> SessionMeta {
    let mut meta = thread_meta(id, project_id, created, None);
    meta.pinned_at = Some(created);
    meta.pin_order = key.map(str::to_owned);
    meta
}

fn sidebar_root<'a>(
    stores: Vec<Entity<WorkspaceStore>>,
    window_state: &Entity<WindowState>,
    cx: &'a mut TestAppContext,
) -> (Entity<SessionsSidebar>, &'a mut VisualTestContext) {
    let sidebar = cx.new(|cx| SessionsSidebar::new(stores, window_state.clone(), cx));
    let (_, cx) =
        cx.add_window_view(|window, cx| gpui_base::Root::new(sidebar.clone(), window, cx));
    (sidebar, cx)
}

fn scroll_to_ix(
    sidebar: &Entity<SessionsSidebar>,
    list: &gpui::ListState,
    item_ix: usize,
    offset_y: Pixels,
    cx: &mut VisualTestContext,
) {
    list.scroll_to(gpui::ListOffset {
        item_ix,
        offset_in_item: offset_y,
    });
    sidebar.update(cx, |_, cx| cx.notify());
    draw(cx);
}

fn drag_point(cx: &mut VisualTestContext, from: gpui::Point<Pixels>, to: gpui::Point<Pixels>) {
    let (left, none) = (gpui::MouseButton::Left, gpui::Modifiers::default());
    cx.simulate_mouse_down(from, left, none);
    cx.simulate_mouse_move(from + gpui::point(px(0.), px(8.)), left, none);
    draw(cx);
    cx.simulate_mouse_move(to, left, none);
    draw_settled(cx);
    cx.simulate_mouse_up(to, left, none);
    draw(cx);
}

fn local(id: impl Into<String>) -> ThreadKey {
    ThreadKey {
        host: HostKey::Local,
        session_id: id.into(),
    }
}

impl SessionsSidebar {
    fn navigation_ids(&mut self, cx: &mut Context<Self>) -> Vec<String> {
        self.navigation_threads(cx)
            .into_iter()
            .map(|thread| thread.session_id)
            .collect()
    }
}

fn session(id: &str, parent_id: Option<&str>) -> SessionMeta {
    let mut meta = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/project"), None);
    meta.id = id.to_string();
    meta.title = id.to_string();
    meta.parent_session_id = parent_id.map(str::to_string);
    meta
}

fn scripted_sidebar(
    cx: &mut TestAppContext,
    sessions: Vec<SessionMeta>,
    projects: Vec<Project>,
    summary: IndexSummary,
) -> ScriptedHost {
    let host = ScriptedHost::local(cx);
    host.seed_settings(Default::default());
    host.push(
        Topic::Index,
        ServerEvent::IndexSnapshot(IndexSnapshot {
            sessions,
            projects,
            summary,
        }),
    );
    host
}

fn ack_commands(
    host: &ScriptedHost,
    keep: fn(&Command) -> bool,
) -> std::sync::Arc<std::sync::Mutex<Vec<Command>>> {
    let recorded = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let host_recorded = recorded.clone();
    let outgoing = host.outgoing.clone();
    let incoming = host.incoming.clone();
    std::thread::spawn(move || {
        while let Ok(line) = outgoing.recv_blocking() {
            let message = decode_client_line(&line).unwrap();
            let reply = match message.payload {
                ClientPayload::Query(Query::Ping) => tcode_protocol::HostMessage::QueryResult {
                    id: message.id,
                    result: Ok(QueryResponse::Pong),
                },
                ClientPayload::Command(command) => {
                    if keep(&command) {
                        host_recorded.lock().unwrap().push(command);
                    }
                    tcode_protocol::HostMessage::Ack {
                        id: message.id,
                        result: Ok(CommandResponse::Unit),
                    }
                }
                _ => continue,
            };
            let _ = incoming.send_blocking(encode_line(&reply).unwrap());
        }
    });
    recorded
}

fn phone_row(sidebar: &SessionsSidebar, id: &str) -> Rc<CompactThreadRow> {
    sidebar
        .compact_model
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .find_map(|row| match row {
            CompactListRow::Thread(row) if row.state.thread.session_id == id => Some(row.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the phone lists {id}"))
}

#[gpui::test]
fn a_phone_row_says_whether_its_thread_was_cut_off_works_runs_background_work_or_waits(
    cx: &mut TestAppContext,
) {
    #[derive(Clone, Copy, PartialEq)]
    enum Doing {
        Turn,
        Background,
        Watch,
    }
    let summary = |doing: Doing| IndexSummary {
        activity: HashMap::from([(
            "background".into(),
            tcode_protocol::SessionActivity {
                working: doing == Doing::Turn,
                turn_running: doing == Doing::Turn,
                background: tcode_protocol::BackgroundActivity {
                    tasks: (doing == Doing::Background).into(),
                    agents: 0,
                },
                wakes: tcode_protocol::ThreadWakes {
                    pull_requests: if doing == Doing::Watch {
                        vec![tcode_core::pull_request::PullRequestKey::new(
                            "github.com",
                            "sample/project",
                            1048,
                        )]
                    } else {
                        Vec::new()
                    },
                    ..Default::default()
                },
                ..session_activity()
            },
        )]),
        ..Default::default()
    };
    let project = Project::from_root(PathBuf::from("/project"));
    let mut meta = session("background", None);
    meta.project_id = Some(project.id.clone());
    let cut_off = SessionMeta {
        cut_off: Some(tcode_core::project::CutOff {
            at: 1,
            cause: tcode_core::project::CutOffCause::Quit,
            waiting: None,
            background_only: false,
            unsent: false,
            continues_natively: false,
            continues_on_restart: false,
        }),
        ..meta.clone()
    };
    let host = scripted_sidebar(
        cx,
        vec![meta.clone()],
        vec![project],
        summary(Doing::Background),
    );
    let store = host.store.clone();
    store.update(cx, |store, cx| store.show_alone("background".into(), cx));
    let window_state = cx.new(|_| WindowState::default().with_compact(true));
    let (sidebar, cx) = cx.add_window_view(|_, cx| {
        SessionsSidebar::new(vec![store.clone()], window_state.clone(), cx)
    });
    resize_phone(cx);
    for (meta, doing, expected) in [
        (&meta, Doing::Background, StatusKind::Background),
        (&meta, Doing::Turn, StatusKind::Working),
        (&meta, Doing::Watch, StatusKind::Waiting),
        (&cut_off, Doing::Watch, StatusKind::Interrupted),
        (&cut_off, Doing::Turn, StatusKind::Working),
    ] {
        host.push(
            Topic::Index,
            ServerEvent::IndexUpsertSession(Box::new(meta.clone())),
        );
        host.push(
            Topic::Index,
            ServerEvent::IndexSummaryReplaced(summary(doing)),
        );
        cx.run_until_parked();
        draw(cx);
        draw(cx);
        assert!(cx.debug_bounds("compact-row-background").is_some());
        sidebar.read_with(cx, |sidebar, _| {
            let row = phone_row(sidebar, "background");
            let status = RowStatus::of(&row.state, row.working).unwrap();
            assert_eq!(status.kind, expected);
        });
    }
}

#[gpui::test]
fn a_lead_row_names_its_waiting_agent_after_a_whole_verb(cx: &mut TestAppContext) {
    let long = "Implement CSV export for every report ".repeat(12);
    let project = Project::from_root(PathBuf::from("/project"));
    let sessions = [
        ("lead-short", None, "lead-short"),
        ("agent-short", Some("lead-short"), "Explore"),
        ("mirror", Some("lead-short"), "mirror"),
        ("lead-long", None, "lead-long"),
        ("agent-long", Some("lead-long"), long.as_str()),
        ("lead-native", None, "lead-native"),
        ("lead-run", None, "lead-run"),
    ]
    .map(|(id, parent, title)| {
        let mut meta = session(id, parent);
        meta.title = title.into();
        meta.project_id = Some(project.id.clone());
        meta.native_subagent = (id == "mirror").then(|| "spawn-1".into());
        meta
    });
    let waiting = tcode_protocol::SessionActivity {
        waiting_for_input: true,
        ..session_activity()
    };
    let asks = |agent_type: &str, description: &str, run: Option<&str>| {
        let asker = tcode_protocol::SubagentAsking {
            item_id: "asker".into(),
            agent_type: agent_type.into(),
            description: description.into(),
            kind: tcode_protocol::AskingKind::Approval,
            run: run.map(str::to_owned),
        };
        tcode_protocol::SessionActivity {
            asking: vec![asker],
            ..session_activity()
        }
    };
    let summary = IndexSummary {
        activity: HashMap::from([
            ("agent-short".into(), waiting.clone()),
            ("agent-long".into(), waiting),
            ("lead-native".into(), asks("Plan", "Plan the move", None)),
            (
                "lead-run".into(),
                asks("workflow-subagent", "top shelf", Some("run")),
            ),
        ]),
        ..Default::default()
    };
    let host = scripted_sidebar(cx, sessions.to_vec(), vec![project], summary);
    let store = host.store.clone();
    let window_state = cx.new(|_| WindowState::default());
    let (sidebar, cx) = cx.add_window_view(|_, cx| {
        SessionsSidebar::new(vec![store.clone()], window_state.clone(), cx)
    });
    for (compact, width) in [(false, 320.), (true, 393.)] {
        window_state.update(cx, |state, cx| state.set_compact(compact, cx));
        resize(cx, width, 800.);
        draw_settled(cx);
        let row_prefix = if compact {
            "compact-row"
        } else {
            "sidebar-thread"
        };
        for lead in ["lead-short", "lead-long", "lead-native", "lead-run"] {
            assert!(
                cx.debug_bounds(format!("{row_prefix}-{lead}").leak())
                    .is_some()
            );
            assert!(
                cx.debug_bounds(format!("row-status-verb-{lead}").leak())
                    .is_some()
            );
            assert!(
                cx.debug_bounds(format!("row-model-{lead}").leak())
                    .is_some()
            );
        }
    }
    sidebar.read_with(cx, |sidebar, _| {
        let asking = StatusKind::Agent(crate::store::SubThreadState::Asking);
        for (lead, kind, agent) in [
            ("lead-short", asking, "Explore"),
            ("lead-long", asking, long.as_str()),
            ("lead-native", StatusKind::Approval, "Plan"),
            ("lead-run", StatusKind::Approval, "top shelf"),
        ] {
            let row = phone_row(sidebar, lead);
            assert_eq!(
                RowStatus::of(&row.state, row.working),
                Some(RowStatus {
                    kind,
                    name: Some(agent.to_owned().into()),
                }),
                "{lead}'s row names its agent"
            );
        }
    });
    assert!(cx.debug_bounds("compact-row-agent-short").is_none());
    assert!(cx.debug_bounds("compact-row-mirror").is_none());
}

fn remote_host(
    cx: &mut TestAppContext,
    host_id: &str,
    viewer: bool,
    threads: &[(&str, u64)],
) -> LiveHost {
    LiveHost::remote(cx, host_id, viewer, |disk, root| {
        let project = Project::from_root(root.to_path_buf());
        disk.upsert_project(&project).unwrap();
        for (id, at) in threads {
            let mut meta = session(id, None);
            meta.project_id = Some(project.id.clone());
            meta.id = (*id).into();
            meta.title = (*id).into();
            meta.created_at = *at;
            meta.updated_at = *at;
            disk.upsert_meta(&meta).unwrap();
        }
    })
}

fn listed(host: &LiveHost, cx: &TestAppContext) -> Vec<String> {
    host.store.read_with(cx, |store, _| {
        store
            .flat_sessions()
            .iter()
            .map(|meta| meta.id.clone())
            .collect()
    })
}

fn assert_tops(selectors: &[&str], cx: &mut VisualTestContext) {
    let mut prev = None;
    for sel in selectors {
        let top = cx
            .debug_bounds((*sel).to_owned().leak())
            .unwrap_or_else(|| panic!("{sel} is drawn"))
            .top();
        assert!(prev.is_none_or(|p| p < top), "{selectors:?} out of order");
        prev = Some(top);
    }
}

fn switch_compact(
    window_state: &Entity<WindowState>,
    sidebar: &Entity<SessionsSidebar>,
    compact: bool,
    clear_settled: bool,
    cx: &mut VisualTestContext,
) {
    window_state.update(cx, |state, cx| {
        state.compact = compact;
        cx.notify();
    });
    cx.run_until_parked();
    sidebar.update(cx, |sidebar, cx| {
        if clear_settled {
            sidebar.expanded_settled.clear();
            sidebar.settled_limits.clear();
        }
        sidebar.compact_model_dirty = true;
        cx.notify();
    });
    draw_settled(cx);
}

fn assert_row_order(
    sidebar: &Entity<SessionsSidebar>,
    expected: &[String],
    compact: bool,
    cx: &mut VisualTestContext,
) {
    let ids = sidebar.update(cx, |sidebar, cx| sidebar.navigation_ids(cx));
    assert_eq!(ids, expected, "compact={compact}");
    let mut previous = None;
    for id in ids {
        let prefix = if compact {
            "compact-row"
        } else {
            "sidebar-thread"
        };
        let top = cx
            .debug_bounds(format!("{prefix}-{id}").leak())
            .unwrap_or_else(|| panic!("missing visible row {id} (compact={compact})"))
            .top();
        assert!(
            previous.is_none_or(|prev| top > prev),
            "{id} compact={compact}"
        );
        previous = Some(top);
    }
}

fn sidebar_over_two_hosts<'a>(
    cx: &'a mut TestAppContext,
    layout: SidebarLayout,
    a: &[(&str, u64)],
    b: &[(&str, u64)],
    height: f32,
) -> (
    Entity<SessionsSidebar>,
    Entity<WindowState>,
    LiveHost,
    LiveHost,
    &'a mut VisualTestContext,
) {
    cx.update(crate::test_client::init);
    cx.update(|cx| DevicePreferences::set_sidebar_layout(layout, cx));
    let (a, b) = (
        remote_host(cx, "host-a", false, a),
        remote_host(cx, "host-b", false, b),
    );
    let window_state = cx.new(|_| WindowState::default());
    let (sidebar, cx) = sidebar_root(vec![a.store.clone(), b.store.clone()], &window_state, cx);
    resize(cx, 320., height);
    draw_settled(cx);
    (sidebar, window_state, a, b, cx)
}

#[gpui::test]
fn canceling_inline_rename_on_the_phone_discards_the_unsaved_title(cx: &mut TestAppContext) {
    cx.update(crate::window_seam::force_mobile_layout);
    let mut live = LiveHost::new(cx, "sidebar-rename-test", |session_store, root| {
        let project = Project::from_root(root.to_path_buf());
        let mut meta = session("rename-thread", None);
        meta.project_id = Some(project.id.clone());
        meta.title = "Original title".into();
        session_store.upsert_project(&project).unwrap();
        session_store.upsert_meta(&meta).unwrap();
    });
    let store = live.store.clone();
    let window_state = cx.new(|_| WindowState::default());
    let (sidebar, cx) = sidebar_root(vec![store.clone()], &window_state, cx);
    window_state.update(cx, |state, cx| {
        state.set_compact(true, cx);
        state.go(crate::window_state::Destination::Threads, cx);
    });
    resize(cx, 360., 800.);
    long_press(cx, "compact-row-rename-thread");
    draw_settled(cx);
    let rename = cx
        .debug_bounds("menu-item-0")
        .expect("thread menu opens")
        .center();
    tap(cx, 1, rename);
    draw_settled(cx);
    cx.simulate_input("Edited");
    let (val, caret) = sidebar.read_with(cx, |s, cx| {
        let input = s
            .renaming
            .as_ref()
            .expect("Rename starts editing")
            .input
            .clone();
        (
            input.read(cx).value().to_string(),
            input.read(cx).text_bounds().unwrap().center(),
        )
    });
    assert_eq!(val, "Edited", "Rename starts with the whole title selected");
    tap(cx, 1, caret);
    assert_eq!(
        window_state.read_with(cx, |s, _| s.destination()),
        crate::window_state::Destination::Threads,
        "tapping the rename editor must not open the thread"
    );
    cx.simulate_click(caret, gpui::Modifiers::default());
    draw(cx);
    assert_eq!(
        window_state.read_with(cx, |s, _| s.destination()),
        crate::window_state::Destination::Threads,
        "clicking the rename editor must not open the thread"
    );
    cx.simulate_click(gpui::point(px(340.), px(760.)), gpui::Modifiers::default());
    draw(cx);
    cx.update(|_, cx| assert!(sidebar.read(cx).renaming.is_none()));
    live.round_trip(cx);
    assert_eq!(
        store.read_with(cx, |s, _| s
            .thread_meta("rename-thread")
            .map(|m| m.title.clone())),
        Some("Original title".into())
    );
    live.shutdown(cx);
}

#[gpui::test]
fn dismissing_a_phone_rows_menu_keeps_the_selection_and_the_next_tap_opens(
    cx: &mut TestAppContext,
) {
    let live = LiveHost::new(cx, "menu-selection", |disk, root| {
        let project = Project::from_root(root.to_path_buf());
        disk.upsert_project(&project).unwrap();
        for index in 0..12 {
            let mut meta = session(&format!("menu-{index}"), None);
            meta.project_id = Some(project.id.clone());
            meta.updated_at = 1000 - index;
            meta.created_at = meta.updated_at;
            disk.upsert_meta(&meta).unwrap();
        }
    });
    let store = live.store.clone();
    let navigation = cx.new(|_| WindowState::default().with_compact(true));
    let (_, cx) = cx
        .add_window_view(|_, cx| SessionsSidebar::new(vec![store.clone()], navigation.clone(), cx));
    resize_phone(cx);
    live.shutdown(cx);
    draw(cx);
    let a = cx.debug_bounds("compact-row-menu-0").unwrap();
    let b = cx.debug_bounds("compact-row-menu-8").unwrap();
    touch(cx, 1, gpui::TouchPhase::Started, a.center());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(801));
    cx.run_until_parked();
    touch(cx, 1, gpui::TouchPhase::Ended, a.center());
    let menu = cx
        .debug_bounds("tcode-popup-menu")
        .expect("long press opens menu");
    let outside = gpui::point(b.left() + px(12.), b.center().y);
    assert!(!menu.contains(&outside));
    let selected = store.read_with(cx, |store, _| store.open_threads());
    let destination = navigation.read_with(cx, |state, _| state.destination());
    tap(cx, 2, outside);
    draw_settled(cx);
    assert!(cx.debug_bounds("tcode-popup-menu").is_none());
    assert_eq!(
        store.read_with(cx, |store, _| store.open_threads()),
        selected
    );
    assert_eq!(
        navigation.read_with(cx, |state, _| state.destination()),
        destination
    );
    tap(cx, 3, b.center());
    draw_settled(cx);
    assert_eq!(
        store.read_with(cx, |store, _| store.open_threads()),
        ["menu-8"]
    );
}

fn compact_list_has_project_headers(
    cx: &mut TestAppContext,
    projects: usize,
    quick_chat: bool,
) -> bool {
    use tcode_client::host::ClientHost as _;
    cx.update(crate::test_client::init);
    let root = ScratchDir::new(&format!("sidebar-{projects}-project"));
    let device = || tcode_traverse::NativeClientHost::new(root.join("device"), "phone");
    let client: std::rc::Rc<dyn tcode_client::host::ClientHost> = std::rc::Rc::new(device());
    cx.update(|cx| DevicePreferences::install(client, cx));
    let user_directories = tcode_services::user_files::UserDirectories {
        home: None,
        documents: Some(root.join("documents")),
    };
    let scratch = user_directories.scratch_root().unwrap();
    let seeded: Vec<Project> = (0..projects)
        .map(|index| {
            Project::from_root(if quick_chat && index == 0 {
                scratch.clone()
            } else {
                root.join(format!("project-{index}"))
            })
        })
        .collect();
    let mut live = LiveHost::with_services(
        cx,
        &format!("sidebar-{projects}-host"),
        HostServices {
            user_directories,
            ..HostServices::default()
        },
        |disk, _| {
            for (index, project) in seeded.iter().enumerate() {
                let mut meta = session(&format!("thread-{index}"), None);
                meta.project_id = Some(project.id.clone());
                meta.updated_at = 100 + index as u64;
                meta.created_at = meta.updated_at;
                disk.upsert_project(project).unwrap();
                disk.upsert_meta(&meta).unwrap();
            }
        },
    );
    let store = live.store.clone();
    let window_state = cx.new(|_| WindowState::default().with_compact(true));
    let (sidebar, cx) =
        cx.add_window_view(|_, cx| SessionsSidebar::new(vec![store.clone()], window_state, cx));
    sidebar.update(cx, |_, cx| {
        cx.notify();
    });
    resize_phone(cx);
    assert!(
        cx.debug_bounds("compact-thread-list").is_some(),
        "the seeded threads are listed"
    );
    assert_eq!(
        cx.update(|_, cx| DevicePreferences::sidebar_layout(cx)),
        SidebarLayout::Flat
    );
    assert!(cx.debug_bounds("compact-group-header").is_none());
    for index in 0..projects {
        assert!(
            cx.debug_bounds(if index == 0 {
                if quick_chat {
                    "compact-project-Quick thread"
                } else {
                    "compact-project-project-0"
                }
            } else {
                "compact-project-project-1"
            })
            .is_some(),
            "Recent names each project in the subtitle"
        );
    }
    if projects == 2 {
        assert!(
            cx.debug_bounds("compact-row-thread-1").unwrap().top()
                < cx.debug_bounds("compact-row-thread-0").unwrap().top(),
            "the later thread leads across projects"
        );
    }
    click_draw(cx, "compact-layout-toggle");
    assert_eq!(
        device().load_preferences().unwrap().sidebar_layout,
        Some(SidebarLayout::Grouped),
        "the actual header action persists this device's choice"
    );
    draw_settled(cx);
    let headers = cx.debug_bounds("compact-group-header").is_some();
    if quick_chat {
        assert!(store.read_with(cx, |store, _| {
            store.projects().iter().all(|p| !p.quick_chat)
        }));
        assert!(cx.debug_bounds("compact-group-Quick threads").is_some());
    }
    if projects > 1 {
        for collapsed in [true, false] {
            click(cx, "compact-group-header");
            live.wait_until(cx, "the project toggle to reach the replica", |cx| {
                store.read_with(cx, |store, _| {
                    seeded
                        .iter()
                        .any(|project| store.is_project_collapsed(&project.id))
                }) == collapsed
            });
            draw_settled(cx);
            let visible = ["compact-row-thread-0", "compact-row-thread-1"]
                .into_iter()
                .filter(|selector| cx.debug_bounds(selector).is_some())
                .count();
            assert_eq!(
                visible,
                if collapsed { 1 } else { 2 },
                "the folder action hides and restores its threads"
            );
        }
    }

    live.shutdown(cx);
    headers
}

#[gpui::test]
fn compact_recent_orders_projects_and_switches_to_persisted_grouped_view(cx: &mut TestAppContext) {
    assert!(
        !compact_list_has_project_headers(cx, 1, false),
        "a single project needs no header to separate it from anything"
    );
    assert!(
        compact_list_has_project_headers(cx, 2, false),
        "two projects need their headers back"
    );
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
    assert!(compact_list_has_project_headers(cx, 1, true));
    assert!(compact_list_has_project_headers(cx, 2, true));
}

#[gpui::test]
fn the_share_item_toggles_the_project_in_a_space_on_its_machine(cx: &mut TestAppContext) {
    let _locale_guard = english_locale(cx);
    let host = ScriptedHost::remote("studio", "Studio", cx);
    let store = host.store.clone();
    cx.update(|cx| DevicePreferences::set_sidebar_layout(SidebarLayout::Grouped, cx));
    let project = proj("a", false);
    let thread = thread_meta("thread", &project.id, 1, None);
    host.seed_settings(Default::default());
    host.seed_index(vec![project], vec![thread]);
    let window_state = cx.new(|_| WindowState::default());
    let (sidebar, cx) =
        cx.add_window_view(|_, cx| SessionsSidebar::new(vec![store.clone()], window_state, cx));
    cx.simulate_resize(size(px(320.), px(900.)));

    let mut shared: Vec<String> = Vec::new();
    let mut hidden = false;
    let mut asked: Vec<Vec<String>> = Vec::new();
    let mut serve = |cx: &mut VisualTestContext| {
        for _ in 0..4 {
            cx.run_until_parked();
            for message in host.drain_outgoing() {
                let state = |shared: &Vec<String>, hidden: bool| {
                    hosting_state(
                        "studio",
                        None,
                        vec![space_info("design", shared.clone(), hidden)],
                    )
                };
                match message.payload {
                    ClientPayload::Subscribe(s) if s.topic == Topic::Hosting => host.push_req(
                        message.id,
                        Topic::Hosting,
                        ServerEvent::HostingReplaced(Box::new(state(&shared, hidden))),
                    ),
                    ClientPayload::Query(Query::Hosting { action }) => {
                        match action {
                            HostingAction::Spaces(SpaceAction::SetProjects {
                                project_ids, ..
                            }) => {
                                asked.push(project_ids.clone());
                                shared = project_ids;
                            }
                            HostingAction::Spaces(SpaceAction::SetHiddenFromThreads {
                                hidden: next,
                                ..
                            }) => hidden = next,
                            _ => {}
                        }
                        host.reply_query(
                            message.id,
                            Ok(QueryResponse::Hosting(state(&shared, hidden))),
                        );
                    }
                    ClientPayload::Subscribe(_) | ClientPayload::Command(_) => {
                        host.ack(message.id, Ok(CommandResponse::Unit));
                    }
                    _ => {}
                }
            }
        }
        draw(cx);
    };
    serve(cx);
    assert!(cx.debug_bounds("project-header-a").is_some());
    assert!(cx.debug_bounds("project-shared-a").is_none());

    let share = spaces::ToggleShare {
        space_id: "design".into(),
        project_id: "a".into(),
    };
    sidebar.update_in(cx, |s, w, cx| s.on_toggle_share(&share, w, cx));
    serve(cx);
    assert!(cx.debug_bounds("project-shared-a").is_some());
    assert!(cx.debug_bounds("sidebar-thread-thread").is_some());
    cx.update(|_, cx| DevicePreferences::set_sidebar_layout(SidebarLayout::Flat, cx));
    serve(cx);
    draw_settled(cx);
    assert!(cx.debug_bounds("sidebar-thread-thread").is_some());

    let spaces = cx.update(|_, cx| spaces::for_store(&store, cx)).unwrap();
    spaces
        .update(cx, |s, cx| {
            s.act(
                vec![SpaceAction::SetHiddenFromThreads {
                    id: "design".into(),
                    hidden: true,
                }],
                cx,
            )
        })
        .detach();
    serve(cx);
    draw_settled(cx);
    assert!(cx.debug_bounds("sidebar-thread-thread").is_none());

    sidebar.update_in(cx, |s, w, cx| s.on_toggle_share(&share, w, cx));
    serve(cx);
    assert!(cx.debug_bounds("sidebar-thread-thread").is_some());
    cx.update(|_, cx| DevicePreferences::set_sidebar_layout(SidebarLayout::Grouped, cx));
    serve(cx);
    draw_settled(cx);
    assert!(cx.debug_bounds("project-shared-a").is_none());
    drop(serve);
    assert_eq!(asked, [vec!["a".to_string()], vec![]]);
}

#[gpui::test]
fn a_flat_thread_menu_reaches_its_projects_menu(cx: &mut TestAppContext) {
    let _locale_guard = english_locale(cx);
    let mut quick = proj("quick", false);
    quick.quick_chat = true;
    let host = scripted_sidebar(
        cx,
        vec![
            thread_meta("thread", "project", 2, None),
            thread_meta("chat", "quick", 1, None),
        ],
        vec![proj("project", false), quick],
        Default::default(),
    );
    cx.update(|cx| DevicePreferences::set_sidebar_layout(SidebarLayout::Flat, cx));
    let window_state = cx.new(|_| WindowState::default());
    let (_, cx) = sidebar_root(vec![host.store.clone()], &window_state, cx);
    resize(cx, 900., 900.);
    draw_settled(cx);
    let open_last = |row: &'static str, cx: &mut VisualTestContext| {
        let row = cx.debug_bounds(row).expect(row).center();
        cx.simulate_mouse_down(row, gpui::MouseButton::Right, Default::default());
        cx.simulate_mouse_up(row, gpui::MouseButton::Right, Default::default());
        draw_settled(cx);
        cx.simulate_keystrokes("up right");
        draw_settled(cx);
        assert!(cx.debug_bounds("tcode-popup-menu").is_some());
    };
    open_last("sidebar-thread-chat", cx);
    cx.simulate_keystrokes("escape");
    draw_settled(cx);
    assert!(
        cx.debug_bounds("tcode-popup-menu").is_none(),
        "a quick thread has no project submenu to dismiss first"
    );

    open_last("sidebar-thread-thread", cx);
    cx.simulate_keystrokes("enter");
    draw_settled(cx);
    assert!(
        cx.update(|window, cx| crate::overlay::dialog_open(window, cx)),
        "the project's first action opens its dialog"
    );
}

#[gpui::test]
fn the_grouped_list_keeps_the_readers_place_as_threads_change(cx: &mut TestAppContext) {
    let project = proj("project", false);
    let other = proj("other", false);
    let mut sessions: Vec<_> = (0..60)
        .map(|index| thread_meta(&format!("virtual-{index}"), "project", 1_000 - index, None))
        .collect();
    sessions.push(thread_meta("other-0", "other", 1, None));
    let host = scripted_sidebar(
        cx,
        sessions.clone(),
        vec![project.clone(), other.clone()],
        Default::default(),
    );
    cx.update(|cx| DevicePreferences::set_sidebar_layout(SidebarLayout::Grouped, cx));
    let store = host.store.clone();
    store.update(cx, |store, cx| store.show_alone("virtual-0".into(), cx));
    let window_state = cx.new(|_| WindowState::default());
    let (sidebar, cx) =
        cx.add_window_view(|_, cx| SessionsSidebar::new(vec![store.clone()], window_state, cx));
    resize(cx, 300., 800.);
    click(cx, "show-more-project");

    let far_row = |sidebar: &SessionsSidebar| {
        sidebar
            .grouped_row_keys
            .iter()
            .position(|(_, id)| id == "virtual-30")
            .unwrap()
    };
    let list = sidebar.read_with(cx, |s, _| s.grouped_list_state.clone());
    scroll_to_ix(
        &sidebar,
        &list,
        sidebar.read_with(cx, |s, _| far_row(s)),
        px(0.),
        cx,
    );
    assert!(cx.debug_bounds("sidebar-thread-virtual-30").is_some());

    sessions.insert(0, thread_meta("virtual-new", "project", 2_000, None));
    let apply = |sessions: &Vec<SessionMeta>, cx: &mut VisualTestContext| {
        host.seed_index(vec![project.clone(), other.clone()], sessions.clone());
        cx.run_until_parked();
        draw(cx);
    };
    apply(&sessions, cx);
    sidebar.read_with(cx, |s, _| {
        assert_eq!(
            s.grouped_list_state.logical_scroll_top().item_ix,
            far_row(s)
        );
    });
    assert!(cx.debug_bounds("sidebar-thread-virtual-30").is_some());

    let top = sidebar.read_with(cx, |s, _| far_row(s));
    sessions
        .iter_mut()
        .find(|m| m.id == "virtual-30")
        .unwrap()
        .archived_at = Some(1);
    apply(&sessions, cx);
    sidebar.read_with(cx, |s, _| {
        assert_eq!(s.grouped_list_state.logical_scroll_top().item_ix, top)
    });
    assert!(cx.debug_bounds("sidebar-thread-virtual-31").is_some());

    scroll_to_ix(&sidebar, &list, 0, px(0.), cx);
    sessions
        .iter_mut()
        .find(|m| m.id == "other-0")
        .unwrap()
        .updated_at = 5_000;
    apply(&sessions, cx);
    sidebar.read_with(cx, |s, _| {
        assert_eq!(s.grouped_row_keys[0].1, "other");
        assert_eq!(s.grouped_list_state.logical_scroll_top().item_ix, 0);
    });
    assert!(cx.debug_bounds("sidebar-thread-other-0").is_some());
}

struct ShelfHost {
    host: ScriptedHost,
    window_state: Entity<WindowState>,
    sidebar: Entity<SessionsSidebar>,
    _outside: gpui::Task<()>,
}

fn new_sidebar_shelf<'a>(
    cx: &'a mut TestAppContext,
    sessions: Vec<SessionMeta>,
    projects: Vec<Project>,
    selected: &str,
    before_seed: impl FnOnce(&Entity<WorkspaceStore>, &mut TestAppContext),
) -> (ShelfHost, &'a mut VisualTestContext) {
    let host = ScriptedHost::unseeded(crate::store::WorkspaceAttachment::Local, cx);
    let (index, outside) = crate::store::tests::host_index(sessions, projects, Default::default());
    let _outside = crate::store::tests::answer_outside_index(
        cx,
        host.outgoing.clone(),
        host.incoming.clone(),
        outside,
    );
    crate::shell::tests::shell_behind(&host.store, cx);
    before_seed(&host.store, cx);
    crate::store::tests::seed_full_scope(&host.store, &host.incoming, Vec::new(), cx);
    host.seed_settings(Default::default());
    host.push(Topic::Index, ServerEvent::IndexSnapshot(index));
    host.store
        .update(cx, |store, cx| store.show_thread(selected.into(), cx));
    let window_state = cx.new(|_| WindowState::default());
    let (sidebar, cx) = cx.add_window_view(|_, cx| {
        SessionsSidebar::new(vec![host.store.clone()], window_state.clone(), cx)
    });
    (
        ShelfHost {
            host,
            window_state,
            sidebar,
            _outside,
        },
        cx,
    )
}

#[gpui::test]
fn settled_shelf_pages_without_expanding_for_selection_and_navigation_matches_rows(
    cx: &mut TestAppContext,
) {
    let _locale_guard = english_locale(cx);
    let project = proj("sample", false);
    let sessions = (0..8)
        .map(|i| thread_meta(&format!("active-{i}"), &project.id, 100 - i, None))
        .chain(
            (0..40)
                .map(|i| thread_meta(&format!("settled-{i}"), &project.id, 100 - i, Some(100 - i))),
        )
        .collect();
    let (shelf, cx) = new_sidebar_shelf(
        cx,
        sessions,
        vec![project, proj("other-sample", false)],
        "settled-39",
        |_, _| {},
    );
    let (store, window_state, sidebar) = (&shelf.host.store, &shelf.window_state, &shelf.sidebar);
    store.update(cx, |store, cx| store.open_thread("settled-39", cx));
    cx.simulate_resize(size(px(393.), px(6000.)));
    for compact in [false, true] {
        switch_compact(window_state, sidebar, compact, true, cx);
        let selector = |id: &str| -> &'static str {
            let prefix = if compact {
                "compact-row"
            } else {
                "sidebar-thread"
            };
            format!("{prefix}-{id}").leak()
        };
        let verify = |cx: &mut VisualTestContext, limit: usize| {
            let expected: Vec<String> = (0..8)
                .map(|i| format!("active-{i}"))
                .chain((0..limit).map(|i| format!("settled-{i}")))
                .chain(std::iter::once("settled-39".into()))
                .collect();
            assert_row_order(sidebar, &expected, compact, cx);
        };
        verify(cx, 0);
        assert!(cx.debug_bounds(selector("settled-0")).is_none());
        click_draw(cx, "settled-recent");
        verify(cx, 10);
        assert!(cx.debug_bounds(selector("settled-10")).is_none());
        click_draw(cx, "settled-more-recent");
        verify(cx, 35);
        assert!(cx.debug_bounds(selector("settled-35")).is_none());
        click_draw(cx, "settled-recent");
        verify(cx, 0);
        click_draw(cx, "settled-recent");
        verify(cx, 10);
    }
}

#[gpui::test]
fn the_threads_list_keeps_its_offset_across_the_shelf_and_selection(cx: &mut TestAppContext) {
    let _locale_guard = english_locale(cx);
    let project = proj("sample", false);
    let sessions = (0..40)
        .map(|i| thread_meta(&format!("active-{i}"), &project.id, 1_000 - i, None))
        .chain(
            (0..30)
                .map(|i| thread_meta(&format!("settled-{i}"), &project.id, 500 - i, Some(500 - i))),
        )
        .collect();
    let (shelf, cx) = new_sidebar_shelf(cx, sessions, vec![project], "settled-20", |store, cx| {
        crate::store::tests::place_shown_threads(store, cx);
    });
    let (store, incoming, sidebar) = (&shelf.host.store, &shelf.host.incoming, &shelf.sidebar);
    cx.run_until_parked();
    cx.simulate_resize(size(px(393.), px(852.)));
    draw(cx);
    let list = sidebar.read_with(cx, |s, _| s.flat_list_state.clone());
    scroll_to_ix(sidebar, &list, 35, px(20.), cx);
    let offset = list.logical_scroll_top();
    let first = |cx: &mut VisualTestContext| {
        sidebar.read_with(cx, |s, _| {
            s.flat_row_keys[s.flat_list_state.logical_scroll_top().item_ix].clone()
        })
    };
    let top_row = first(cx);
    let unchanged = |cx: &mut VisualTestContext, after: &str| {
        assert_eq!(first(cx), top_row, "top row after {after}");
        assert_eq!(
            list.logical_scroll_top().offset_in_item,
            offset.offset_in_item,
            "offset after {after}"
        );
    };

    click_draw(cx, "settled-recent");
    assert!(cx.debug_bounds("sidebar-thread-settled-0").is_some());
    unchanged(cx, "opening the shelf");
    click_draw(cx, "settled-recent");
    assert!(cx.debug_bounds("sidebar-thread-settled-0").is_none());
    unchanged(cx, "closing the shelf");

    click_draw(cx, "settled-recent");
    let listed = |cx: &mut VisualTestContext| sidebar.update(cx, |s, cx| s.navigation_ids(cx));
    assert!(listed(cx).contains(&"settled-20".to_string()));
    click_draw(cx, "sidebar-thread-active-35");
    assert_eq!(store.read_with(cx, |s, _| s.open_threads()), ["active-35"]);
    assert!(!listed(cx).contains(&"settled-20".to_string()));
    unchanged(cx, "selecting a row");

    let (kind, lifted) = top_row.clone();
    assert_eq!(kind, "thread");
    let mut sessions = store.read_with(cx, |s, _| s.sidebar_sessions().to_vec());
    sessions
        .iter_mut()
        .find(|m| m.id == lifted)
        .unwrap()
        .updated_at = 2_000;
    crate::test_client::push_event(
        incoming,
        tcode_protocol::Topic::Index,
        tcode_protocol::ServerEvent::IndexSnapshot(tcode_protocol::IndexSnapshot {
            sessions,
            projects: store.read_with(cx, |s, _| s.projects()),
            summary: Default::default(),
        }),
    );
    cx.run_until_parked();
    draw(cx);
    assert_eq!(listed(cx)[0], lifted);
    let top = list.logical_scroll_top();
    assert_eq!(
        (top.item_ix, top.offset_in_item),
        (offset.item_ix, offset.offset_in_item)
    );
}

#[gpui::test]
fn an_open_shelfs_header_stays_in_reach_until_its_threads_have_passed(cx: &mut TestAppContext) {
    let _locale_guard = english_locale(cx);
    let sessions = (0..10)
        .map(|i| thread_meta(&format!("old-{i}"), "first", 500 - i, Some(500 - i)))
        .chain((0..5).map(|i| thread_meta(&format!("next-{i}"), "second", 100 - i, None)))
        .chain((0..5).map(|i| thread_meta(&format!("last-{i}"), "third", 50 - i, None)))
        .collect();
    let projects = ["first", "second", "third"].map(|id| proj(id, false));
    let (shelf, cx) = new_sidebar_shelf(cx, sessions, projects.to_vec(), "next-0", |_, cx| {
        cx.update(|cx| DevicePreferences::set_sidebar_layout(SidebarLayout::Grouped, cx))
    });
    let (window_state, sidebar) = (&shelf.window_state, &shelf.sidebar);
    cx.run_until_parked();
    resize(cx, 393., 420.);
    for compact in [false, true] {
        switch_compact(window_state, sidebar, compact, true, cx);
        let area = sidebar.read_with(cx, |sidebar, _| {
            if compact {
                sidebar.compact_list_state.viewport_bounds()
            } else {
                sidebar.grouped_list_state.viewport_bounds()
            }
        });
        let scroll = |cx: &mut VisualTestContext, by: Pixels| {
            cx.simulate_event(gpui::ScrollEvent {
                position: area.center(),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), -by)),
                ..Default::default()
            });
            draw_settled(cx);
        };
        click(cx, "settled-first");
        scroll(cx, px(200.));
        let header = cx.debug_bounds("settled-first").unwrap();
        assert_eq!(header.top(), area.top(), "compact={compact}");

        click(cx, "settled-first");
        let header = cx.debug_bounds("settled-first").unwrap();
        assert!(area.contains(&header.center()), "compact={compact}");
        let first = if compact {
            "compact-row-old-0"
        } else {
            "sidebar-thread-old-0"
        };
        assert!(cx.debug_bounds(first).is_none(), "compact={compact}");

        click(cx, "settled-first");
        scroll(cx, px(10_000.));
        assert!(
            cx.debug_bounds("settled-first").is_none(),
            "compact={compact}"
        );
        scroll(cx, px(-10_000.));
        click(cx, "settled-first");
    }
}

#[gpui::test]
fn the_project_view_keeps_a_settled_shelf_per_project(cx: &mut TestAppContext) {
    let _locale_guard = english_locale(cx);
    let projects = ["lead", "mixed", "many"].map(|id| proj(id, id == "lead"));
    let mut agent = thread_meta("lead-agent", "lead", 900, None);
    agent.parent_session_id = Some("lead-settled-0".into());
    let mut sessions = vec![
        thread_meta("lead-settled-0", "lead", 60, Some(60)),
        pinned_meta("lead-pinned", "lead", 50, Some("n")),
        thread_meta("lead-settled-1", "lead", 30, Some(70)),
        thread_meta("lead-settled-2", "lead", 20, Some(20)),
        agent,
        thread_meta("mixed-a", "mixed", 300, None),
        thread_meta("mixed-old", "mixed", 200, Some(200)),
        thread_meta("mixed-b", "mixed", 100, None),
    ];
    sessions.extend((0..8).map(|i| thread_meta(&format!("many-{i}"), "many", 10 + i, None)));
    sessions.push(thread_meta("many-settled-0", "many", 41, Some(41)));
    sessions.push(thread_meta("many-settled-1", "many", 40, Some(40)));
    let (shelf, cx) = new_sidebar_shelf(cx, sessions, projects.to_vec(), "mixed-a", |_, cx| {
        cx.update(|cx| DevicePreferences::set_sidebar_layout(SidebarLayout::Grouped, cx))
    });
    let (store, window_state, sidebar) = (&shelf.host.store, &shelf.window_state, &shelf.sidebar);
    cx.run_until_parked();
    resize(cx, 393., 2000.);
    let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    let lead = |open: bool| {
        let mut rows = ids(&["lead-pinned"]);
        if open {
            rows.extend(ids(&["lead-settled-1", "lead-settled-0", "lead-settled-2"]));
        }
        rows
    };
    let mixed = ids(&["mixed-a", "mixed-b"]);
    let many = |shown: u64, open: bool| {
        let mut rows = (0..shown)
            .map(|index| format!("many-{}", 7 - index))
            .collect::<Vec<_>>();
        if open {
            rows.extend(ids(&["many-settled-0", "many-settled-1"]));
        }
        rows
    };
    let expected = |shown: u64, lead_open: bool, many_open: bool| {
        lead(lead_open)
            .into_iter()
            .chain(mixed.clone())
            .chain(many(shown, many_open))
            .collect::<Vec<_>>()
    };
    for compact in [false, true] {
        store.update(cx, |store, cx| store.show_thread("mixed-a".into(), cx));
        switch_compact(window_state, sidebar, compact, true, cx);
        let shelves = sidebar.update(cx, |sidebar, cx| {
            if compact {
                sidebar
                    .compact_model(None, cx)
                    .rows
                    .iter()
                    .filter_map(|row| match row {
                        CompactListRow::Settled { key, count, .. } => Some((key.clone(), *count)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            } else {
                let lists = sidebar.thread_lists(cx);
                sidebar
                    .grouped_rows(&lists, cx)
                    .into_iter()
                    .filter_map(|(row, _)| match row {
                        GroupedListRow::Settled { host, group, count } => {
                            Some((lists[host].groups[group].project.id.clone(), count))
                        }
                        _ => None,
                    })
                    .collect()
            }
        });
        assert_eq!(
            shelves,
            [("lead".into(), 3), ("mixed".into(), 1), ("many".into(), 2)],
            "compact={compact}"
        );
        let verify = |cx: &mut VisualTestContext, ids: Vec<String>| {
            assert_row_order(sidebar, &ids, compact, cx);
        };
        assert!(
            cx.debug_bounds(if compact {
                "compact-group-Quick threads"
            } else {
                "quick-chats-header"
            })
            .is_some()
        );
        assert!(cx.debug_bounds("project-header-lead").is_none());
        let shelf_top = cx.debug_bounds("settled-lead").unwrap().top();
        let pinned = if compact {
            "compact-row-lead-pinned"
        } else {
            "sidebar-thread-lead-pinned"
        };
        assert!(cx.debug_bounds(pinned).unwrap().top() < shelf_top);
        assert!(cx.debug_bounds("settled-mixed").is_some());
        let shown = if compact {
            8
        } else {
            verify(cx, expected(6, false, false));
            click(cx, "show-more-many");
            8
        };
        verify(cx, expected(shown, false, false));
        click(cx, "settled-lead");
        verify(cx, expected(shown, true, false));
        if compact {
            let shown_times = sidebar.update(cx, |sidebar, cx| {
                sidebar
                    .compact_model(None, cx)
                    .rows
                    .iter()
                    .filter_map(|row| match row {
                        CompactListRow::Thread(row)
                            if ["lead-settled-1", "mixed-a"].contains(&row.meta.id.as_str()) =>
                        {
                            Some((row.meta.id.clone(), row.timestamp))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            });
            assert_eq!(
                shown_times,
                [("lead-settled-1".into(), 70), ("mixed-a".into(), 300)]
            );
        }
        click(cx, "settled-lead");
        verify(cx, expected(shown, false, false));
        store.update(cx, |store, cx| {
            store.show_thread("many-settled-1".into(), cx);
            store.open_thread("many-settled-1", cx);
        });
        for _ in 0..2 {
            cx.run_until_parked();
            crate::test_frames::draw_settled(cx);
        }
        verify(cx, expected(shown, false, true));

        shelf.host.seed_settings(tcode_core::settings::Settings {
            collapsed_projects: vec!["mixed".into()],
            ..Default::default()
        });
        cx.run_until_parked();
        draw_settled(cx);
        assert_eq!(
            sidebar.update(cx, |sidebar, cx| sidebar.navigation_ids(cx)),
            lead(false)
                .into_iter()
                .chain(many(8, true))
                .collect::<Vec<_>>(),
            "a collapsed project lists nothing; compact={compact}"
        );
        shelf.host.seed_settings(Default::default());
        cx.run_until_parked();
    }
}

#[gpui::test]
fn a_thread_pinned_from_a_scrolled_list_leads_pinned_on_screen(cx: &mut TestAppContext) {
    let _locale_guard = english_locale(cx);
    let host = ScriptedHost::manual(crate::store::WorkspaceAttachment::Local, cx);
    let projects = ["alpha", "beta"].map(|id| proj(id, false));
    let mut sessions: Vec<_> = (0..60)
        .map(|i| {
            thread_meta(
                &format!("thread-{i}"),
                &projects[i as usize % 2].id,
                1_000 - i,
                None,
            )
        })
        .collect();
    for (meta, key) in sessions.iter_mut().zip(["h", "n"]) {
        meta.pinned_at = Some(1);
        meta.pin_order = Some(key.into());
    }
    host.seed_settings(Default::default());
    host.seed_index(projects.to_vec(), sessions.clone());
    let store = host.store.clone();
    let mut driver = LocalHostDriver::from_link(host.link.clone());
    let recorded = ack_commands(&host, |cmd| matches!(cmd, Command::PinSession { .. }));
    driver.wait_until(cx, "the threads", |cx| {
        store.read_with(cx, |store, _| !store.flat_sessions().is_empty())
    });
    let window_state = cx.new(|_| WindowState::default());
    let (sidebar, cx) = sidebar_root(vec![store.clone()], &window_state, cx);
    resize_phone(cx);

    for (compact, id) in [(false, "thread-30"), (true, "thread-40")] {
        switch_compact(&window_state, &sidebar, compact, false, cx);
        let selector: &'static str = format!(
            "{}-{id}",
            if compact {
                "compact-row"
            } else {
                "sidebar-thread"
            }
        )
        .leak();
        let list = sidebar.read_with(cx, |sidebar, _| {
            if compact {
                sidebar.compact_list_state.clone()
            } else {
                sidebar.flat_list_state.clone()
            }
        });
        let target = if compact {
            sidebar.update(cx, |sidebar, cx| {
                sidebar
                    .compact_model(None, cx)
                    .rows
                    .iter()
                    .position(|row| matches!(row, CompactListRow::Thread(row) if row.meta.id == id))
                    .expect("target thread")
            })
        } else {
            28
        };
        scroll_to_ix(&sidebar, &list, target, px(0.), cx);
        assert!(cx.debug_bounds(selector).is_some(), "{id} is on screen");

        sidebar.update_in(cx, |sidebar, window, cx| {
            sidebar.on_pin(&ThreadPin(local(id)), window, cx)
        });
        driver.wait_until(cx, "pin command reaches the host", |_| {
            !recorded.lock().unwrap().is_empty()
        });
        let pins = std::mem::take(&mut *recorded.lock().unwrap());
        let first = store.read_with(cx, |store, _| store.flat_sessions()[0].pin_order.clone());
        let [
            Command::PinSession {
                session_id: pinned,
                order_key: Some(key),
            },
        ] = pins.as_slice()
        else {
            panic!("{pins:?}");
        };
        assert_eq!(pinned, id);
        assert!(key.as_str() < first.unwrap().as_str(), "{key} leads Pinned");
        let meta = sessions.iter_mut().find(|meta| meta.id == id).unwrap();
        meta.pinned_at = Some(2);
        meta.pin_order = Some(key.clone());
        host.seed_index(projects.to_vec(), sessions.clone());
        driver.wait_until(cx, "the pin", |cx| {
            store.read_with(cx, |store, _| {
                store
                    .thread_meta(id)
                    .is_some_and(|meta| meta.pinned_at.is_some())
            })
        });
        draw(cx);

        let ids = sidebar.update(cx, |sidebar, cx| sidebar.navigation_ids(cx));
        assert_eq!(ids[0], id, "compact={compact}");
        let row = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the pinned row is drawn; compact={compact}"));
        let viewport = list.viewport_bounds();
        assert!(
            row.top() >= viewport.top() && row.bottom() <= viewport.bottom(),
            "the pinned row {row:?} lies inside the list {viewport:?}; compact={compact}"
        );
    }

    switch_compact(&window_state, &sidebar, false, false, cx);
    let list = sidebar.read_with(cx, |sidebar, _| sidebar.flat_list_state.clone());
    scroll_to_ix(&sidebar, &list, 28, px(0.), cx);
    let anchor = sidebar.read_with(cx, |sidebar, _| sidebar.flat_row_keys[28].clone());
    sessions.push(thread_meta("started-elsewhere", "alpha", 2_000, None));
    host.seed_index(projects.to_vec(), sessions.clone());
    driver.wait_until(cx, "the new thread", |cx| {
        store.read_with(cx, |store, _| {
            store.thread_meta("started-elsewhere").is_some()
        })
    });
    draw(cx);
    sidebar.read_with(cx, |sidebar, _| {
        let top = sidebar.flat_list_state.logical_scroll_top().item_ix;
        assert_eq!(sidebar.flat_row_keys[top], anchor);
    });
}

#[gpui::test]
fn pinned_rows_lead_and_a_drag_or_undo_writes_their_keys(cx: &mut TestAppContext) {
    let _locale_guard = english_locale(cx);
    let host = ScriptedHost::manual(crate::store::WorkspaceAttachment::Local, cx);
    let mut reopened = thread_meta("reopened", "sample", 10, None);
    reopened.unsettled_at = Some(99);
    let sessions = vec![
        thread_meta("settled", "sample", 60, Some(70)),
        thread_meta("shown", "sample", 100, None),
        thread_meta("busy", "sample", 1_000, None),
        reopened,
        thread_meta("fresh", "sample", 95, None),
        pinned_meta("pin-old", "sample", 80, None),
        pinned_meta("pin-new", "sample", 90, None),
        pinned_meta("pin-c", "sample", 3, Some("w")),
        pinned_meta("pin-b", "sample", 1, Some("t")),
        pinned_meta("pin-a", "sample", 2, Some("f")),
    ];
    host.seed_settings(Default::default());
    host.seed_index(vec![proj("sample", false)], sessions);
    let store = host.store.clone();
    store.update(cx, |store, cx| store.show_alone("shown".into(), cx));
    let mut driver = LocalHostDriver::from_link(host.link.clone());
    let recorded = ack_commands(&host, |command| {
        matches!(
            command,
            Command::PinSession { .. }
                | Command::UnpinSession { .. }
                | Command::ReorderPinned { .. }
                | Command::SettleSession { .. }
                | Command::UnsettleSession { .. }
        )
    });
    driver.wait_until(cx, "the threads", |cx| {
        store.read_with(cx, |store, _| !store.flat_sessions().is_empty())
    });
    let window_state = cx.new(|_| WindowState::default());
    let (sidebar, cx) = sidebar_root(vec![store.clone()], &window_state, cx);
    resize(cx, 393., 2000.);
    let sent = |cx: &mut VisualTestContext, driver: &mut LocalHostDriver, expected: usize| {
        driver.wait_until(cx, "lifecycle commands reach the host", |_| {
            recorded.lock().unwrap().len() >= expected
        });
        driver.round_trip(cx);
        std::mem::take(&mut *recorded.lock().unwrap())
    };
    sent(cx, &mut driver, 0);
    draw(cx);
    let order: Vec<String> = [
        "pin-a", "pin-b", "pin-c", "pin-new", "pin-old", "busy", "shown", "reopened", "fresh",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    for compact in [false, true] {
        switch_compact(&window_state, &sidebar, compact, false, cx);
        assert_row_order(&sidebar, &order, compact, cx);
    }
    switch_compact(&window_state, &sidebar, false, false, cx);

    let row = |cx: &mut VisualTestContext, id: &str| {
        cx.debug_bounds(format!("sidebar-thread-{id}").leak())
            .unwrap()
    };
    let (from, target) = (row(cx, "fresh").center(), row(cx, "busy"));
    drag_point(
        cx,
        from,
        gpui::point(target.center().x, target.top() + px(4.)),
    );
    assert_eq!(
        sent(cx, &mut driver, 0),
        vec![],
        "Active is not arranged by hand"
    );

    let (from, target) = (row(cx, "fresh").center(), row(cx, "pin-b"));
    drag_point(
        cx,
        from,
        gpui::point(target.center().x, target.top() + px(4.)),
    );
    let commands = sent(cx, &mut driver, 1);
    let [
        Command::PinSession {
            session_id,
            order_key: Some(key),
        },
    ] = commands.as_slice()
    else {
        panic!("{commands:?}");
    };
    assert_eq!(session_id, "fresh");
    assert!("f" < key.as_str() && key.as_str() < "t", "{key}");

    let (left, none) = (gpui::MouseButton::Left, gpui::Modifiers::default());
    let start = row(cx, "busy").center();
    cx.simulate_mouse_down(start, left, none);
    cx.simulate_mouse_move(start + gpui::point(px(0.), px(8.)), left, none);
    draw(cx);
    let target = row(cx, "pin-a");
    cx.simulate_mouse_move(target.center(), left, none);
    draw(cx);
    cx.simulate_keystrokes("escape");
    draw(cx);
    cx.simulate_mouse_up(target.center(), left, none);
    draw(cx);
    assert_eq!(sent(cx, &mut driver, 0), vec![], "Escape cancels the drag");

    sidebar.update_in(cx, |sidebar, window, cx| {
        sidebar.on_unpin(&ThreadUnpin(local("pin-a")), window, cx)
    });
    assert_eq!(
        sent(cx, &mut driver, 1),
        vec![Command::UnpinSession {
            session_id: "pin-a".into()
        }]
    );
    sidebar.update_in(cx, |sidebar, window, cx| sidebar.undo_lifecycle(window, cx));
    assert_eq!(
        sent(cx, &mut driver, 1),
        vec![Command::PinSession {
            session_id: "pin-a".into(),
            order_key: Some("f".into()),
        }]
    );

    sidebar.update_in(cx, |sidebar, window, cx| {
        sidebar.on_move(&ThreadMove(local("pin-a"), true), window, cx)
    });
    let commands = sent(cx, &mut driver, 1);
    let [
        Command::ReorderPinned {
            session_id,
            order_key,
        },
    ] = commands.as_slice()
    else {
        panic!("{commands:?}");
    };
    assert_eq!(session_id, "pin-a");
    assert!(
        "t" < order_key.as_str() && order_key.as_str() < "w",
        "{order_key}"
    );

    sidebar.update_in(cx, |sidebar, window, cx| {
        sidebar.settle_thread(&local("pin-b"), window, cx)
    });
    assert_eq!(
        sent(cx, &mut driver, 1),
        vec![Command::SettleSession {
            session_id: "pin-b".into()
        }]
    );
    sidebar.update_in(cx, |sidebar, window, cx| sidebar.undo_lifecycle(window, cx));
    assert_eq!(
        sent(cx, &mut driver, 2),
        vec![
            Command::UnsettleSession {
                session_id: "pin-b".into()
            },
            Command::PinSession {
                session_id: "pin-b".into(),
                order_key: Some("t".into()),
            },
        ]
    );
    driver.link.close();
}

#[gpui::test]
fn a_machine_that_lets_this_device_only_view_it_starts_no_thread(cx: &mut TestAppContext) {
    let _locale_guard = english_locale(cx);
    cx.update(crate::test_client::init);
    cx.update(|cx| DevicePreferences::set_sidebar_layout(SidebarLayout::Grouped, cx));
    let (a, b) = (
        remote_host(cx, "host-a", true, &[("a-thread", 2)]),
        remote_host(cx, "host-b", false, &[("b-thread", 1)]),
    );
    let window_state = cx.new(|_| WindowState::default());
    let (sidebar, cx) = sidebar_root(vec![a.store.clone(), b.store.clone()], &window_state, cx);
    cx.simulate_resize(size(px(320.), px(800.)));
    draw_settled(cx);
    let _ = sidebar;
    let project = |host: &LiveHost, cx: &mut VisualTestContext| {
        host.store
            .read_with(cx, |store, _| store.projects()[0].id.clone())
    };
    let (project_a, project_b) = (project(&a, cx), project(&b, cx));
    let drawn =
        |selector: String, cx: &mut VisualTestContext| cx.debug_bounds(selector.leak()).is_some();
    assert!(drawn(format!("project-header-host-a/{project_a}"), cx));
    assert!(
        !drawn(format!("new-thread-host-a/{project_a}"), cx),
        "no thread starts on the machine that lets this device only view it"
    );
    assert!(drawn("host-view-only-host-a".into(), cx));
    assert!(
        drawn(format!("new-thread-host-b/{project_b}"), cx),
        "the other machine keeps its own"
    );
    assert!(!drawn("host-view-only-host-b".into(), cx));
    b.shutdown(cx);
}

#[gpui::test]
fn two_hosts_list_their_projects_and_threads_under_their_captions(cx: &mut TestAppContext) {
    let _locale_guard = english_locale(cx);
    let (_, window_state, a, b, cx) = sidebar_over_two_hosts(
        cx,
        SidebarLayout::Grouped,
        &[("shared", 300), ("a-only", 200)],
        &[("shared", 250), ("b-only", 100)],
        800.,
    );
    let project = |host: &LiveHost, cx: &mut VisualTestContext| {
        host.store
            .read_with(cx, |store, _| store.projects()[0].id.clone())
    };
    let (project_a, project_b) = (project(&a, cx), project(&b, cx));
    let drawn =
        |selector: &str, cx: &mut VisualTestContext| cx.debug_bounds(selector.to_owned().leak());
    let order = [
        "host-caption-host-a".to_owned(),
        format!("project-header-host-a/{project_a}"),
        "sidebar-thread-host-a/shared".into(),
        "sidebar-thread-host-a/a-only".into(),
        "host-caption-host-b".into(),
        format!("project-header-host-b/{project_b}"),
        "sidebar-thread-host-b/shared".into(),
        "sidebar-thread-host-b/b-only".into(),
    ];
    let order_refs: Vec<&str> = order.iter().map(String::as_str).collect();
    assert_tops(&order_refs, cx);

    let shown = Rc::new(std::cell::RefCell::new(Vec::new()));
    for (host, store) in [("host-a", &a.store), ("host-b", &b.store)] {
        let shown = shown.clone();
        cx.update(|_, cx| {
            cx.subscribe(store, move |_, event: &crate::store::ShowThread, _| {
                shown.borrow_mut().push((host, event.session_id.clone()));
            })
            .detach()
        });
    }
    let row = drawn("sidebar-thread-host-b/shared", cx).unwrap();
    cx.simulate_click(row.center(), gpui::Modifiers::default());
    draw(cx);
    assert_eq!(*shown.borrow(), [("host-b", "shared".to_owned())]);

    let heading = drawn("host-caption-host-a", cx).unwrap();
    cx.simulate_click(heading.center(), gpui::Modifiers::default());
    draw_settled(cx);
    for selector in &order[1..4] {
        assert!(drawn(selector, cx).is_none(), "{selector} folds away");
    }
    for selector in order.iter().take(1).chain(&order[4..]) {
        assert!(drawn(selector, cx).is_some(), "{selector} stays");
    }

    window_state.update(cx, |state, cx| state.set_compact(true, cx));
    draw_settled(cx);
    let compact = [
        "host-caption-host-a",
        "host-caption-host-b",
        "compact-row-host-b/shared",
        "compact-row-host-b/b-only",
    ];
    assert_tops(&compact, cx);
    assert!(drawn("compact-row-host-a/shared", cx).is_none());
    let heading = drawn("host-caption-host-a", cx).unwrap();
    cx.simulate_click(heading.center(), gpui::Modifiers::default());
    draw_settled(cx);
    let opened = drawn("compact-row-host-a/shared", cx).expect("host A's section opens");
    assert!(heading.top() < opened.top() && opened.top() < drawn(compact[1], cx).unwrap().top());

    a.shutdown(cx);
    b.shutdown(cx);
}

#[gpui::test]
fn a_thread_carried_over_another_hosts_row_lands_among_its_own(cx: &mut TestAppContext) {
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
    let (_, _, mut a, mut b, cx) = sidebar_over_two_hosts(
        cx,
        SidebarLayout::Flat,
        &[("a1", 300), ("a2", 250), ("a3", 100)],
        &[("b1", 280), ("b2", 200)],
        800.,
    );
    let row = |id: &str, cx: &mut VisualTestContext| {
        cx.debug_bounds(format!("sidebar-thread-{id}").leak())
            .unwrap_or_else(|| panic!("{id} is drawn"))
    };
    let drawn = |cx: &mut VisualTestContext| {
        let mut rows: Vec<_> = [
            "host-a/a1",
            "host-a/a2",
            "host-a/a3",
            "host-b/b1",
            "host-b/b2",
        ]
        .into_iter()
        .map(|id| (row(id, cx).top(), id))
        .collect();
        rows.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        rows.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
    };
    assert_eq!(
        drawn(cx),
        [
            "host-a/a1",
            "host-b/b1",
            "host-a/a2",
            "host-b/b2",
            "host-a/a3"
        ]
    );
    assert!(
        cx.debug_bounds("flat-host-host-b/b1").is_some(),
        "a row names its host"
    );

    for (host, ids) in [(&mut a, &["a1", "a2", "a3"][..]), (&mut b, &["b1", "b2"])] {
        for (id, key) in ids.iter().zip(["f", "n", "t"]) {
            host.driver.command(
                cx,
                Command::PinSession {
                    session_id: (*id).into(),
                    order_key: Some(key.into()),
                },
            );
        }
        let store = host.store.clone();
        host.driver.wait_until(cx, "the pins", |cx| {
            store.read_with(cx, |store, _| {
                store
                    .flat_sessions()
                    .iter()
                    .all(|meta| meta.pinned_at.is_some())
            })
        });
    }
    crate::test_frames::draw_settled(cx);
    assert_eq!(
        drawn(cx),
        [
            "host-a/a1",
            "host-b/b1",
            "host-a/a2",
            "host-b/b2",
            "host-a/a3"
        ],
        "the pinned rows of two hosts merge by time"
    );

    let (from, over) = (row("host-a/a3", cx), row("host-b/b1", cx));
    drag_point(
        cx,
        from.center(),
        gpui::point(over.center().x, over.top() + px(4.)),
    );
    let store = a.store.clone();
    a.driver.wait_until(cx, "the move", |cx| {
        store.read_with(cx, |store, _| {
            store
                .flat_sessions()
                .iter()
                .map(|meta| meta.id.as_str())
                .eq(["a1", "a3", "a2"])
        })
    });
    b.driver.step(cx);
    assert_eq!(listed(&b, cx), ["b1", "b2"]);
    assert!(
        b.store.read_with(cx, |store, _| store
            .flat_sessions()
            .iter()
            .map(|meta| meta.pin_order.as_deref())
            .eq([Some("f"), Some("n")])),
        "the other host is not asked to move anything"
    );
    crate::test_frames::draw_settled(cx);
    assert_eq!(
        drawn(cx),
        [
            "host-a/a1",
            "host-b/b1",
            "host-b/b2",
            "host-a/a3",
            "host-a/a2"
        ],
        "host A's arranged order holds among host B's rows by time"
    );

    a.shutdown(cx);
    b.shutdown(cx);
}

#[gpui::test]
fn a_host_going_down_leaves_the_other_hosts_rows_and_scroll(cx: &mut TestAppContext) {
    use tcode_client::{ConnectionFailure, ConnectionState};
    let _locale_guard = crate::settings::TestLocaleGuard::acquire();
    crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
    cx.update(|cx| cx.set_reduce_motion(true));
    let a: Vec<(String, u64)> = (0..30)
        .map(|index| (format!("a-{index:02}"), 1_000 - 2 * index))
        .collect();
    let b: Vec<(String, u64)> = (0..5)
        .map(|index| (format!("b-{index}"), 999 - 2 * index))
        .collect();
    fn refs(threads: &[(String, u64)]) -> Vec<(&str, u64)> {
        threads.iter().map(|(id, at)| (id.as_str(), *at)).collect()
    }
    let (sidebar, window_state, a, b, cx) =
        sidebar_over_two_hosts(cx, SidebarLayout::Flat, &refs(&a), &refs(&b), 400.);
    let list = sidebar.read_with(cx, |sidebar, _| sidebar.flat_list_state.clone());
    let keys = |cx: &mut VisualTestContext| {
        sidebar.read_with(cx, |sidebar, _| sidebar.flat_row_keys.clone())
    };
    let scroll_to = |item_ix, cx: &mut VisualTestContext| {
        list.scroll_to(gpui::ListOffset {
            item_ix,
            offset_in_item: px(10.),
        });
        sidebar.update(cx, |_, cx| cx.notify());
        draw(cx);
    };
    fn host_a(keys: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
        keys.iter()
            .filter(|(_, id)| id.starts_with("host-a/"))
            .cloned()
            .collect()
    }
    for (state, refused) in [
        (
            ConnectionState::Reconnecting {
                attempt: 1,
                reason: Some(ConnectionFailure::Unreachable(None)),
            },
            false,
        ),
        (
            ConnectionState::Offline {
                reason: ConnectionFailure::AuthenticationRejected,
            },
            true,
        ),
    ] {
        let before = keys(cx);
        let anchor = before
            .iter()
            .position(|key| *key == ("thread", "host-a/a-20".to_owned()))
            .expect("a-20 is listed");
        scroll_to(anchor, cx);
        let top = cx
            .debug_bounds("sidebar-thread-host-a/a-20")
            .expect("a-20 is drawn")
            .top();

        b.driver.link.set_connection_state(state.clone());
        cx.run_until_parked();
        draw(cx);
        let after = keys(cx);
        assert_eq!(host_a(&after), host_a(&before), "{state:?}");
        assert_eq!(
            cx.debug_bounds("sidebar-thread-host-a/a-20")
                .map(|row| row.top()),
            Some(top),
            "{state:?}"
        );
        assert!(
            !after.iter().any(|(_, id)| id.starts_with("host-b/")),
            "{state:?} lists none of its threads"
        );
        let show = |machine: Option<&str>, cx: &mut VisualTestContext| {
            let strip = vec![
                strip_entry("host-a", "Atlas"),
                strip_entry("host-b", "Birch"),
            ];
            sidebar.update(cx, |sidebar, cx| {
                sidebar.set_scope_view(group_view(strip, machine), cx)
            });
            draw_settled(cx);
        };
        for (layout, compact) in [
            (SidebarLayout::Flat, false),
            (SidebarLayout::Grouped, false),
            (SidebarLayout::Flat, true),
            (SidebarLayout::Grouped, true),
        ] {
            cx.update(|_, cx| DevicePreferences::set_sidebar_layout(layout, cx));
            switch_compact(&window_state, &sidebar, compact, false, cx);
            show(None, cx);
            assert_eq!(
                cx.debug_bounds("host-caption-host-a").is_some(),
                layout == SidebarLayout::Grouped
            );
            assert!(cx.debug_bounds("host-caption-host-b").is_none());
            assert!(cx.debug_bounds("sidebar-link-state").is_none());
            show(Some("host-b"), cx);
            assert!(cx.debug_bounds("host-caption-host-b").is_none());
            assert!(cx.debug_bounds("sidebar-link-state").is_some());
            assert_eq!(
                cx.debug_bounds("sidebar-pair-again").is_some(),
                refused,
                "{state:?} {layout:?} compact={compact}"
            );
        }
        if refused {
            click(cx, "sidebar-pair-again");
            assert_eq!(
                window_state.read_with(cx, |state, _| state.destination()),
                Destination::Pair
            );
        }
        cx.update(|_, cx| DevicePreferences::set_sidebar_layout(SidebarLayout::Flat, cx));
        switch_compact(&window_state, &sidebar, false, false, cx);
        show(None, cx);
    }

    a.shutdown(cx);
    b.shutdown(cx);
}

fn strip_entry(key: &str, title: &str) -> crate::scope::StripEntry {
    crate::scope::StripEntry {
        key: HostKey::Remote(key.into()),
        title: title.to_owned().into(),
        icon: None,
        this_machine: false,
    }
}

fn group_view(
    strip: Vec<crate::scope::StripEntry>,
    machine: Option<&str>,
) -> crate::scope::ScopeView {
    use crate::scope::{ChoiceKind, ScopeChoice, ScopeView};
    use tcode_client::host::WorkspaceScope;
    let group = |id: &str, machines| ScopeChoice {
        scope: WorkspaceScope::Group {
            group_id: id.into(),
        },
        kind: ChoiceKind::Group,
        title: id.to_owned().into(),
        machines,
    };
    let machine = machine.map(|id| HostKey::Remote(id.into()));
    ScopeView {
        choices: vec![group("home", strip.len()), group("work", 2)],
        selected: group("home", 0).scope,
        visible: match &machine {
            Some(machine) => vec![machine.clone()],
            None => strip.iter().map(|entry| entry.key.clone()).collect(),
        },
        machine,
        strip,
    }
}

fn record_requests(cx: &mut TestAppContext) -> Rc<std::cell::RefCell<Vec<HostRequest>>> {
    let requests = Rc::<std::cell::RefCell<Vec<HostRequest>>>::default();
    let recorded = requests.clone();
    cx.update(|cx| {
        cx.set_global(crate::remote::ClientAttachment::new(
            Rc::new(crate::test_client::TestHost::default()),
            true,
            move |request, _, _| recorded.borrow_mut().push(request),
        ))
    });
    requests
}

#[gpui::test]
fn one_machine_lists_only_its_threads_and_the_others_keep_their_state(cx: &mut TestAppContext) {
    let _locale = english_locale(cx);
    let (sidebar, _, a, b, cx) = sidebar_over_two_hosts(
        cx,
        SidebarLayout::Flat,
        &[("a1", 300)],
        &[("b1", 200), ("b2", 100)],
        800.,
    );
    let show = |machine: Option<&str>, cx: &mut VisualTestContext| {
        let strip = vec![
            strip_entry("host-a", "Atlas"),
            strip_entry("host-b", "Birch"),
        ];
        sidebar.update(cx, |sidebar, cx| {
            sidebar.set_scope_view(group_view(strip, machine), cx)
        });
        draw_settled(cx);
    };
    let listed =
        |cx: &mut VisualTestContext| sidebar.update(cx, |sidebar, cx| sidebar.navigation_ids(cx));
    show(None, cx);
    assert_eq!(listed(cx), ["a1", "b1", "b2"]);
    assert!(cx.debug_bounds("flat-host-host-b/b1").is_some());

    let project = a
        .store
        .read_with(cx, |store, _| store.projects()[0].id.clone());
    let filter = FilterProject(Some(ProjectKey {
        host: HostKey::Remote("host-a".into()),
        project_id: project,
    }));
    cx.update(|window, cx| {
        sidebar.update(cx, |sidebar, cx| {
            sidebar.on_filter_project(&filter, window, cx)
        })
    });
    draw_settled(cx);
    assert_eq!(listed(cx), ["a1"]);

    show(Some("host-b"), cx);
    assert_eq!(listed(cx), ["b1", "b2"]);
    assert!(cx.debug_bounds("sidebar-thread-host-b/b1").is_some());
    assert!(cx.debug_bounds("sidebar-thread-host-a/a1").is_none());
    assert!(cx.debug_bounds("flat-host-host-b/b1").is_none());

    show(None, cx);
    assert_eq!(listed(cx), ["a1"], "the project filter is still host A's");

    cx.update(|_, cx| DevicePreferences::set_sidebar_layout(SidebarLayout::Grouped, cx));
    for compact in [false, true] {
        switch_compact(
            &sidebar.read_with(cx, |sidebar, _| sidebar.window_state.clone()),
            &sidebar,
            compact,
            false,
            cx,
        );
        show(None, cx);
        assert!(cx.debug_bounds("host-caption-host-a").is_some());
        assert!(cx.debug_bounds("host-caption-host-b").is_some());
        show(Some("host-b"), cx);
        assert!(cx.debug_bounds("host-caption-host-b").is_none());
        assert_eq!(listed(cx), ["b1", "b2"], "compact={compact}");
    }

    a.shutdown(cx);
    b.shutdown(cx);
}

#[gpui::test]
fn a_waiting_thread_marks_its_machine_while_another_is_listed(cx: &mut TestAppContext) {
    cx.update(crate::test_client::init);
    let _locale = english_locale(cx);
    let hosts = ["host-a", "host-b"].map(|id| ScriptedHost::remote(id, id, cx));
    for (host, waiting) in hosts.iter().zip([false, true]) {
        let project = proj("project", false);
        let activity = tcode_protocol::SessionActivity {
            waiting_for_approval: waiting,
            ..session_activity()
        };
        host.push(
            Topic::Index,
            ServerEvent::IndexSnapshot(IndexSnapshot {
                sessions: vec![thread_meta("thread", &project.id, 100, None)],
                projects: vec![project],
                summary: IndexSummary {
                    activity: HashMap::from([("thread".into(), activity)]),
                    ..Default::default()
                },
            }),
        );
    }
    let requests = record_requests(cx);
    let window_state = cx.new(|_| WindowState::default());
    let stores = hosts.iter().map(|host| host.store.clone()).collect();
    let (sidebar, cx) = sidebar_root(stores, &window_state, cx);
    resize(cx, 255., 700.);
    let strip = vec![
        strip_entry("host-a", "Atlas"),
        strip_entry("host-b", "Birch"),
    ];
    sidebar.update(cx, |sidebar, cx| {
        sidebar.set_scope_view(group_view(strip, Some("host-a")), cx)
    });
    draw_settled(cx);
    assert!(cx.debug_bounds("sidebar-strip-host-b-asks").is_some());
    assert!(cx.debug_bounds("sidebar-strip-all-asks").is_some());
    assert!(cx.debug_bounds("sidebar-strip-host-a-asks").is_none());

    click(cx, "sidebar-strip-host-b");
    click(cx, "sidebar-strip-all");
    click(cx, "sidebar-scope");
    draw_settled(cx);
    click(cx, "menu-item-2");
    assert_eq!(
        *requests.borrow(),
        [
            HostRequest::Machine(Some(HostKey::Remote("host-b".into()))),
            HostRequest::Machine(None),
            HostRequest::Scope(tcode_client::host::WorkspaceScope::Group {
                group_id: "work".into()
            }),
        ]
    );
}

#[gpui::test]
fn a_selected_machine_stays_in_sight_when_the_strip_overflows(cx: &mut TestAppContext) {
    cx.update(crate::test_client::init);
    let _locale = english_locale(cx);
    let host = ScriptedHost::remote("m0", "m0", cx);
    host.seed_index(vec![], vec![]);
    let requests = record_requests(cx);
    let window_state = cx.new(|_| WindowState::default());
    let (sidebar, cx) = sidebar_root(vec![host.store.clone()], &window_state, cx);
    resize(cx, 220., 700.);
    let strip: Vec<_> = (0..14)
        .map(|index| strip_entry(&format!("m{index}"), &format!("Machine {index}")))
        .collect();
    let show = |machine: Option<&str>, cx: &mut VisualTestContext| {
        sidebar.update(cx, |sidebar, cx| {
            sidebar.set_scope_view(group_view(strip.clone(), machine), cx)
        });
        draw_settled(cx);
    };
    show(None, cx);
    assert!(cx.debug_bounds("sidebar-strip-m13").is_none());
    show(Some("m13"), cx);
    let cell = cx.debug_bounds("sidebar-strip-m13").expect("m13 is drawn");
    let more = cx
        .debug_bounds("sidebar-strip-more")
        .expect("the rest are in a menu");
    assert!(cell.right() < more.left() && more.right() <= px(220.));
    click(cx, "sidebar-strip-more");
    draw_settled(cx);
    click(cx, "menu-item-0");
    let picked = requests.borrow().first().cloned();
    let Some(HostRequest::Machine(Some(HostKey::Remote(picked)))) = picked else {
        panic!("the menu asks for a machine: {picked:?}");
    };
    assert!(
        cx.debug_bounds(format!("sidebar-strip-{picked}").leak())
            .is_none(),
        "the menu holds the machines the strip does not draw"
    );

    show(None, cx);
    window_state.update(cx, |state, cx| state.set_compact(true, cx));
    resize_phone(cx);
    draw_settled(cx);
    let last = |cx: &mut VisualTestContext| cx.debug_bounds("sidebar-strip-m13").unwrap();
    assert!(
        last(cx).left() > px(393.),
        "the last machine starts out of sight"
    );
    show(Some("m13"), cx);
    draw_settled(cx);
    assert!(last(cx).right() < px(393.));
}

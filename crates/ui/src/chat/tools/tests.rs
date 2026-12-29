use std::sync::Arc;

use agent::test_support::{ev, item};
use gpui::{AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext, px};
use tcode_core::session::TimelineEntry;

use super::activity;
use crate::chat::ChatView;
use crate::test_client::LiveHost;
use crate::test_frames::{click_draw, draw_settled, resize};
use crate::window_state::WindowState;

struct ToolThread {
    live: LiveHost,
    chat: Entity<ChatView>,
    scripts: tcode_runtime::app::Scripts,
    scripted: Option<crate::chat::tests::ScriptedHandles>,
}

impl ToolThread {
    fn open<'a>(cx: &'a mut TestAppContext, log: &str) -> (Self, &'a mut VisualTestContext) {
        use tcode_core::project::SessionMeta;
        use tcode_services::store::Mutation;

        cx.update(crate::markdown::init);
        cx.update(|cx| cx.set_reduce_motion(true));
        let scripts = tcode_runtime::app::Scripts::default();
        let services = tcode_runtime::pipe::HostServices {
            provider_launcher: scripts.launcher(),
            ..Default::default()
        };
        let mut session_id = String::new();
        let mut live = LiveHost::with_services(cx, "tool-window-test", services, |disk, root| {
            let meta = SessionMeta::new(agent::ProviderKind::ClaudeCode, root.to_path_buf(), None);
            session_id = meta.id.clone();
            disk.upsert_meta(&meta).expect("persist the thread");
            disk.apply(&[Mutation::replace_event_log(&session_id, log.into())])
                .expect("store the thread's log");
        });
        let store = live.store.clone();
        store.update(cx, |store, cx| store.show_alone(session_id.clone(), cx));
        live.wait_until(cx, "the thread's history", |cx| {
            store.read_with(cx, |store, cx| {
                !store.chat_loading_for(store.sole_thread().as_deref(), cx)
                    && store
                        .with_timeline_for(
                            store.sole_thread().as_deref(),
                            |timeline| !timeline.entries.is_empty(),
                            cx,
                        )
                        .unwrap_or(false)
            })
        });
        let window_state = cx.new(|_| WindowState::default());
        let (chat, cx) = crate::chat::tests::add_chat_window_hosting_dialogs(cx, |window, cx| {
            ChatView::new(store, window_state, Some(session_id), window, cx)
        });
        resize(cx, 1_024., 1_400.);
        draw_settled(cx);
        (
            Self {
                live,
                chat,
                scripts,
                scripted: None,
            },
            cx,
        )
    }

    fn entry(&self, id: &str, cx: &mut VisualTestContext) -> Arc<TimelineEntry> {
        self.live
            .store
            .read_with(cx, |store, cx| {
                store
                    .with_timeline_for(
                        store.sole_thread().as_deref(),
                        |timeline| timeline.entries.clone(),
                        cx,
                    )
                    .unwrap_or_default()
            })
            .into_iter()
            .find(|entry| entry.id == id)
            .unwrap_or_else(|| panic!("no entry {id}"))
    }

    fn verb(&self, id: &str, cx: &mut VisualTestContext) -> Option<String> {
        let entry = self.entry(id, cx);
        let item = activity(&entry, false, std::path::Path::new("/home/user/project"));
        item.header.verb_text(item.status).map(|v| v.to_string())
    }

    fn standing(&self, id: &str, cx: &mut VisualTestContext) -> crate::store::SubThreadState {
        let entry = self.entry(id, cx);
        self.chat.read_with(cx, |chat, cx| {
            chat.timeline
                .read(cx)
                .thread_card(&entry, cx)
                .unwrap_or_else(|| panic!("{id} stands as no card"))
                .state
        })
    }

    fn open_work_log(&self, first: &str, cx: &mut VisualTestContext) {
        click(cx, &format!("worklog-header-0-{first}"));
    }

    fn provider(
        &mut self,
        text: &str,
        events: Vec<agent::AgentEvent>,
        last: &str,
        cx: &mut VisualTestContext,
    ) {
        let store = self.live.store.clone();
        let thread = store
            .read_with(cx, |store, _| store.sole_thread())
            .expect("the thread is shown");
        let scripted = self.scripts.script(agent::ProviderKind::ClaudeCode);
        let (commands, sender) = (scripted.commands.clone(), scripted.events.clone());
        self.live
            .driver
            .command(cx, tcode_protocol::test_support::cmd::send(&thread, text));
        let delivery_id = loop {
            if let agent::SessionCommand::SendTurn { delivery_id, .. } =
                self.live.driver.recv(cx, &commands)
            {
                break delivery_id;
            }
        };
        for event in [
            agent::AgentEvent::TurnAccepted { delivery_id },
            ev::turn_started("live"),
        ]
        .into_iter()
        .chain(events)
        {
            sender.try_send(event).unwrap();
        }
        self.live.wait_until(cx, "the provider's events", |cx| {
            store.read_with(cx, |store, cx| {
                store
                    .with_timeline_for(
                        store.sole_thread().as_deref(),
                        |timeline| timeline.entries.iter().any(|entry| entry.id == last),
                        cx,
                    )
                    .unwrap_or(false)
            })
        });
        draw_settled(cx);
        self.scripted = Some((commands, sender));
    }

    fn shutdown(self, cx: &mut VisualTestContext) {
        self.live.shutdown(cx);
    }
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    click_draw(cx, selector.to_owned().leak());
}

fn shows(cx: &mut VisualTestContext, selector: &str) -> bool {
    cx.debug_bounds(selector.to_owned().leak()).is_some()
}

fn numbered(lines: usize) -> String {
    (1..=lines)
        .map(|line| format!("line {line} of the run"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn shell_log(id: &str, lines: usize) -> String {
    turn_events(
        "Count.",
        [ev::completed(item::cmd_done(
            id,
            &format!("seq 1 {lines}"),
            &numbered(lines),
            Some(0),
        ))],
    )
}

fn copied_between(
    from_bounds: gpui::Bounds<gpui::Pixels>,
    to_bounds: gpui::Bounds<gpui::Pixels>,
    cx: &mut VisualTestContext,
) -> String {
    let from = from_bounds.origin + gpui::point(px(1.), px(1.));
    let to = to_bounds.bottom_right() - gpui::point(px(1.), px(1.));
    cx.simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(to, Some(gpui::MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(to, gpui::MouseButton::Left, Modifiers::default());
    draw_settled(cx);
    cx.dispatch_action(gpui_base::input::Copy);
    cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .unwrap_or_default()
}

fn copied_output(id: &str, cx: &mut VisualTestContext) -> String {
    let output = cx
        .debug_bounds(format!("command-output-{id}").leak())
        .expect("the output's grid");
    copied_between(output, output, cx)
}

fn turn_events(prompt: &str, body: impl IntoIterator<Item = agent::AgentEvent>) -> String {
    std::iter::once((1_000_u64, ev::turn_started("t")))
        .chain(std::iter::once((1_001, ev::user("user", prompt))))
        .chain(
            body.into_iter()
                .enumerate()
                .map(|(i, e)| (2_000 + i as u64, e)),
        )
        .chain(std::iter::once((3_000, ev::turn_done("t"))))
        .map(|(ts, event)| {
            serde_json::to_string(&tcode_core::test_support::stored(ts, event)).unwrap()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[gpui::test]
fn a_call_whose_work_goes_on_in_the_background_says_so_until_it_ends(cx: &mut TestAppContext) {
    use crate::store::SubThreadState;
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let (waited, ag, command, ended) = (
        "toolu_waited",
        "toolu_agent",
        "toolu_command",
        "toolu_ended",
    );
    let sub = |id: &str, status| {
        ev::updated(item::subagent(
            id,
            None,
            "general-purpose",
            "Say OK",
            status,
        ))
    };
    let bg = |id: &str| agent::AgentEvent::ItemBackgrounded {
        item_id: id.into(),
        parent_item_id: None,
    };
    let live = vec![
        sub(waited, agent::ItemStatus::InProgress),
        sub(ag, agent::ItemStatus::InProgress),
        bg(ag),
        ev::updated(agent::ThreadItem {
            id: command.into(),
            parent_item_id: None,
            content: agent::ItemContent::CommandExecution {
                command: "sleep 8 && echo BGDONE".into(),
                input: Vec::new(),
                output: "Command running in background with ID: bhfnwk091.".into(),
                exit_code: None,
                status: agent::ItemStatus::InProgress,
            },
        }),
        bg(command),
        sub(ended, agent::ItemStatus::InProgress),
        bg(ended),
        sub(ended, agent::ItemStatus::Completed),
        ev::assistant("said", "Started."),
    ];
    let (mut thread, cx) = ToolThread::open(cx, &turn_events("Earlier.", []));
    thread.provider("Start them.", live, "said", cx);
    assert_eq!(thread.standing(waited, cx), SubThreadState::Working);
    assert_eq!(thread.standing(ag, cx), SubThreadState::Background);
    assert_eq!(thread.standing(ended, cx), SubThreadState::Completed);
    assert_eq!(
        thread.verb(command, cx).as_deref(),
        Some("Running in background")
    );
    thread.shutdown(cx);
}

#[gpui::test]
fn a_shortened_output_loads_whole_when_asked(cx: &mut TestAppContext) {
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let output = format!(
        "header{}\n{}",
        " ".repeat(tcode_protocol::OUTPUT_PREVIEW_BYTES),
        numbered(32)
    );
    let log = turn_events(
        "Dump it.",
        [ev::completed(item::tool(
            "long",
            "mcp__docs__dump",
            serde_json::json!({ "topic": "everything" }),
            Some(&output),
            agent::ItemStatus::Completed,
        ))],
    );
    let (mut thread, cx) = ToolThread::open(cx, &log);
    thread.open_work_log("long", cx);
    click(cx, "activity-row-long");
    assert!(shows(cx, "load-output-long"), "the preview offers the rest");
    let more = "tool-text-long-output-more";
    assert!(!shows(cx, more));
    click(cx, "load-output-long");
    thread
        .live
        .driver
        .settle_until(cx, "the whole output", |cx| cx.debug_bounds(more).is_some());
    assert!(!shows(cx, "load-output-long"));
    thread.shutdown(cx);
}

#[gpui::test]
fn a_long_command_shows_its_last_lines(cx: &mut TestAppContext) {
    let _locale = crate::settings::TestLocaleGuard::acquire();
    assert!(numbered(300).len() > tcode_protocol::OUTPUT_PREVIEW_BYTES);
    let (mut thread, cx) = ToolThread::open(cx, &shell_log("count", 300));
    thread.open_work_log("count", cx);
    click(cx, "activity-row-count");
    thread
        .live
        .driver
        .settle_until(cx, "the host's screen", |cx| {
            copied_output("count", cx).ends_with("line 300 of the run")
        });
    let shown = copied_output("count", cx);
    assert!(
        shown.starts_with("line 286 of the run\n"),
        "its last rows: {shown}"
    );
    assert!(!shows(cx, "load-output-count"), "nothing left to load");
    thread.shutdown(cx);
}

#[gpui::test]
fn a_shortened_commands_output_is_copied_and_saved_whole(cx: &mut TestAppContext) {
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let lines = 25_000;
    let (mut thread, cx) = ToolThread::open(cx, &shell_log("long", lines));
    thread.open_work_log("long", cx);
    let header = cx.debug_bounds("activity-row-long").expect("the window");
    let open_menu = |cx: &mut VisualTestContext| {
        cx.simulate_mouse_down(
            header.center(),
            gpui::MouseButton::Right,
            Modifiers::default(),
        );
        cx.simulate_mouse_up(
            header.center(),
            gpui::MouseButton::Right,
            Modifiers::default(),
        );
        draw_settled(cx);
    };
    open_menu(cx);
    click(cx, "menu-item-1");
    let whole = numbered(lines);
    thread
        .live
        .driver
        .settle_until(cx, "the whole output copied", |cx| {
            cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
                .as_deref()
                == Some(whole.as_str())
        });

    open_menu(cx);
    click(cx, "menu-item-2");
    thread
        .live
        .driver
        .settle_until(cx, "the save panel", |cx| cx.did_prompt_for_new_path());
    let destination = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    cx.simulate_new_path_selection(|_| Some(destination.clone()));
    thread
        .live
        .driver
        .settle_until(cx, "the whole output saved", |_| {
            std::fs::read_to_string(&destination).is_ok_and(|saved| saved == whole)
        });
    std::fs::remove_file(&destination).expect("remove the saved output");
    thread.shutdown(cx);
}

#[gpui::test]
fn a_selection_runs_from_a_reply_through_a_visualization(cx: &mut TestAppContext) {
    let html = "<p>Build <a href=\"https://example.com\">status</a> <b>green</b></p>\
                <table><tr><th>Step</th><th>Took</th></tr>\
                <tr><td>Compile</td><td>41 s</td></tr></table>";
    let log = turn_events(
        "How did it go?",
        [
            ev::assistant("reply", "The run:"),
            ev::completed(item::tool(
                "page",
                "mcp__tcode_visualize__visualize",
                serde_json::json!({ "title": "Run", "html": html }),
                Some("{\"rendered\":true}"),
                agent::ItemStatus::Completed,
            )),
        ],
    );
    let (thread, cx) = ToolThread::open(cx, &log);
    let reply = cx.debug_bounds("markdown-block-0").expect("the reply");
    let page = cx.debug_bounds("visualize-page-page").expect("the page");
    assert_eq!(
        copied_between(reply, page, cx),
        "The run:\nBuild status green\nStep\tTook\nCompile\t41 s"
    );
    thread.shutdown(cx);
}

#[gpui::test]
fn computer_and_preview_calls_keep_separate_windows_and_screenshots(cx: &mut TestAppContext) {
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let (thread, cx) = ToolThread::open(cx, include_str!("fixtures/run.jsonl"));
    let observe = "toolu_010000000000000000000041:toolu_010000000000000000000042";
    let act = "toolu_010000000000000000000047";
    let script = "call_000000000000000000000053";

    thread.open_work_log(observe, cx);
    let run = format!("activity-row-run-{observe}");
    assert!(shows(cx, &run));
    assert!(shows(cx, "activity-row-run-preview-status"));
    assert!(shows(cx, &format!("activity-row-run-{script}")));
    assert!(shows(cx, "activity-row-thought-after"));
    assert!(shows(cx, "activity-row-command-between"));
    assert!(shows(cx, &format!("image-read-{observe}-0")));
    assert!(shows(cx, "image-read-preview-shot-0"));
    assert!(!shows(cx, &format!("activity-row-{act}")));
    click(cx, &run);
    for inside in [observe, "thought-between", act] {
        assert!(shows(cx, &format!("activity-row-{inside}")), "{inside}");
    }
    assert!(!shows(cx, "activity-row-preview-shot"));
    click(cx, "activity-row-run-preview-status");
    assert!(shows(cx, "activity-row-preview-status"));
    assert!(shows(cx, "activity-row-preview-shot"));
    thread.shutdown(cx);
}

#[gpui::test]
fn a_failed_desktop_step_shows_its_message_on_its_own_row(cx: &mut TestAppContext) {
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let output = [
        r#"{"outcome":"didnt","state_id":"S2","steps":[{"delivery":"ax","outcome":"worked"},"#,
        r#"{"delivery":"none","message":"target title changed","outcome":"didnt"}],"stopped_at":2}"#,
    ]
    .concat();
    let log = turn_events(
        "Press them",
        [ev::completed(item::tool(
            "act",
            "mcp__tcode_computer_use__act_ui",
            serde_json::json!({"state_id": "S1", "actions": [
                {"action": "press", "ref": "@e3"},
                {"action": "press", "ref": "@e4"},
                {"action": "press", "ref": "@e5"},
            ]}),
            Some(&output),
            agent::ItemStatus::Completed,
        ))],
    );
    let (thread, cx) = ToolThread::open(cx, &log);
    thread.open_work_log("act", cx);
    click(cx, "activity-row-run-act");
    click(cx, "activity-row-act");
    let [worked, failed, not_run] = [0, 1, 2].map(|step| {
        let selector = format!("tool-step-act-{step}").leak();
        cx.debug_bounds(selector).expect("a step").size.height
    });
    assert!(failed > worked && failed > not_run);
    thread.shutdown(cx);
}

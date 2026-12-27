use gpui::TouchPhase::{Ended, Moved, Started};

use super::*;

const WIDTH: f32 = 393.;

fn turn(index: usize) -> [agent::AgentEvent; 3] {
    let tid = format!("turn-{index}");
    [
        turn_start(&tid),
        user_done(
            &format!("message-{index}"),
            &format!("Keep reading position {index}\n").repeat(4),
        ),
        turn_done(&tid),
    ]
}

fn serve_long_lead(host: &MountedShell, id: &str) {
    let records: Vec<tcode_core::session::StoredEvent> =
        (0..24).flat_map(turn).map(Into::into).collect();
    host.send([
        ev_status(session_status(id, std::path::Path::new(PANES_CWD))),
        (
            Topic::SessionEvents {
                session_id: id.into(),
            },
            snapshot(24, records),
        ),
    ]);
}

fn serve_agent(host: &MountedShell, id: &str) {
    let text = if id == "mirror" {
        "What is in the agent's own thread, which goes on asking? ".repeat(6)
    } else {
        format!("What is in {id}?")
    };
    serve_log(
        host,
        session_status(id, std::path::Path::new(PANES_CWD)),
        vec![
            turn_start("turn"),
            user_done(&format!("{id}-ask"), &text),
            turn_done("turn"),
        ],
    );
}

fn agent_brief(id: &str) -> &'static str {
    format!("callback-card-message-{id}-ask").leak()
}

fn swipe_edge(cx: &mut VisualTestContext) {
    touch_drag(
        cx,
        1,
        &[
            (Started, 10., 300., 0),
            (Moved, 100., 300., 200),
            (Moved, 200., 300., 200),
            (Ended, 200., 300., 10),
        ],
    );
    settle(cx);
}

#[derive(Clone, Copy, Debug)]
struct Reading {
    question: &'static str,
    top: Pixels,
}

impl Reading {
    fn assert_kept(&self, cx: &mut VisualTestContext) {
        let question = bounds(self.question, cx);
        assert_eq!(question.top(), self.top, "the lead's scroll position");
    }
}

fn mount_lead_scrolled(
    cx: &mut TestAppContext,
) -> (
    Entity<AppShell>,
    MountedShell,
    &mut VisualTestContext,
    Reading,
) {
    let (shell, host, cx) = mount_lead_with_agent(cx);
    as_mobile(cx);
    serve_long_lead(&host, "thread-1");
    await_restore_update(&shell, cx, |store, cx| {
        store.with_timeline_for(Some("thread-1"), |t| t.turns.len(), cx) == Some(24)
    });
    cx.simulate_resize(size(px(WIDTH), px(852.)));
    settle(cx);
    let chat = shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().chat(cx));
    let viewport = chat
        .read_with(cx, |c, _| c.timeline())
        .read_with(cx, |c, _| c.capture_viewport().unwrap());
    cx.simulate_event(gpui::ScrollEvent {
        position: viewport.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(1000.))),
        ..Default::default()
    });
    settle(cx);
    let (question, top) = (0..24)
        .find_map(|index| {
            let selector: &'static str = format!("user-bubble-message-{index}").leak();
            let bounds = cx.debug_bounds(selector)?;
            (bounds.top() >= viewport.top() && bounds.bottom() < viewport.bottom())
                .then_some((selector, bounds.top()))
        })
        .expect("a question on screen");
    (shell, host, cx, Reading { question, top })
}

fn mount_lead_on_phone(
    cx: &mut TestAppContext,
) -> (Entity<AppShell>, MountedShell, &mut VisualTestContext) {
    let (shell, host, cx) = mount_lead_with_agent(cx);
    as_mobile(cx);
    cx.simulate_resize(size(px(WIDTH), px(852.)));
    settle(cx);
    (shell, host, cx)
}

fn open_agent_served(
    shell: &Entity<AppShell>,
    host: &MountedShell,
    id: &str,
    cx: &mut VisualTestContext,
) {
    open_agent_in(&store_of(shell, cx), id, None, cx);
    serve_agent(host, id);
    let owned = id.to_owned();
    await_restore_update(shell, cx, move |store, _| {
        store.timeline_settled_for(&owned)
    });
    settle(cx);
}

fn focused(shell: &Entity<AppShell>, cx: &mut VisualTestContext) -> Option<String> {
    page_id(shell, cx)
}

#[gpui::test]
fn an_edge_swipe_from_an_agent_lands_on_its_lead_where_it_was_left(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx, reading) = mount_lead_scrolled(cx);
    open_agent_served(&shell, &host, "agent-1", cx);
    assert!(cx.debug_bounds(agent_brief("agent-1")).is_some());
    swipe_edge(cx);
    assert_eq!(focused(&shell, cx).as_deref(), Some("thread-1"));
    assert!(cx.debug_bounds(agent_brief("agent-1")).is_none());
    reading.assert_kept(cx);
    store_of(&shell, cx).read_with(cx, |s, _| {
        assert!(!s.is_thread_open("agent-1"));
        assert!(s.timeline_settled_for("thread-1"));
    });
}

#[gpui::test]
fn a_lead_is_held_under_its_agent_until_the_reader_goes_elsewhere(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount_lead_on_phone(cx);
    open_agent_served(&shell, &host, "agent-1", cx);
    let store = store_of(&shell, cx);
    store.read_with(cx, |s, _| {
        assert!(s.is_thread_open("thread-1"));
        assert!(s.timeline_settled_for("thread-1"));
    });
    serve_thread(&host, "thread-2");
    store_show(&store, "thread-2", cx);
    await_restore_update(&shell, cx, |s, _| s.timeline_settled_for("thread-2"));
    settle(cx);
    store.read_with(cx, |s, _| {
        assert!(!s.is_thread_open("thread-1"));
        assert!(!s.is_thread_open("agent-1"));
    });
    click_settle("compact-back", cx);
    assert_eq!(dest(&shell, cx), Destination::Threads);
}

#[gpui::test]
fn an_agent_opened_from_the_panels_stands_on_its_lead(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx, reading) = mount_lead_scrolled(cx);
    shell.update(cx, |s, cx| s.go(Destination::Panel, cx));
    settle(cx);
    open_agent_served(&shell, &host, "agent-1", cx);
    assert!(bound(agent_brief("agent-1"), cx));
    swipe_edge(cx);
    assert_eq!(page_id(&shell, cx).as_deref(), Some("thread-1"));
    reading.assert_kept(cx);
}

#[gpui::test]
fn an_agent_not_opened_from_its_lead_swipes_back_to_it(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount_lead_on_phone(cx);
    click_settle("compact-back", cx);
    let store = store_of(&shell, cx);
    serve_agent(&host, "agent-1");
    store_show(&store, "agent-1", cx);
    draw(cx);
    await_restore_update(&shell, cx, |s, _| s.timeline_settled_for("agent-1"));
    settle(cx);
    serve_thread(&host, "thread-1");
    await_restore_update(&shell, cx, |s, _| s.timeline_settled_for("thread-1"));
    settle(cx);
    swipe_edge(cx);
    assert_eq!(page_id(&shell, cx).as_deref(), Some("thread-1"));
    store.read_with(cx, |s, _| assert!(!s.is_thread_open("agent-1")));
}

fn command_terminal(exit_code: Option<i32>) -> tcode_protocol::TerminalStatus {
    crate::test_client::terminal_status(7, Some("npm test"), exit_code)
}

fn serve_terminals(
    host: &MountedShell,
    id: &str,
    terminals: Vec<tcode_protocol::TerminalStatus>,
    cx: &mut VisualTestContext,
) {
    let mut status = session_status(id, std::path::Path::new(PANES_CWD));
    status.command_terminals = terminals;
    host.send([ev_status(status)]);
    settle(cx);
}

#[gpui::test]
fn an_ended_command_opens_from_the_pill_as_a_page_of_its_own(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount_lead_on_phone(cx);
    serve_terminals(&host, "thread-1", vec![command_terminal(Some(3))], cx);
    let open = |cx: &mut VisualTestContext| {
        click_settle("background-pill", cx);
        click_settle("terminal-row-7", cx);
    };
    open(cx);
    assert_eq!(dest(&shell, cx), Destination::Terminal);
    assert!(bound("terminal-page", cx));
    click_settle("compact-back", cx);
    assert_eq!(dest(&shell, cx), Destination::Thread);
    assert!(!bound("terminal-page", cx));

    open(cx);
    serve_terminals(&host, "thread-1", Vec::new(), cx);
    assert_eq!(dest(&shell, cx), Destination::Thread);
    assert!(!bound("background-pill", cx));
}

#[gpui::test]
fn a_command_of_an_agent_beside_its_lead_opens_over_the_agent(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx) = mount_lead_with_agent(cx);
    let store = store_of(&shell, cx);
    let lead = store.read_with(cx, |s, cx| {
        crate::shell::side_host_for(&s.thread_key("thread-1"), cx)
    });
    open_agent_in(&store, "agent-1", lead, cx);
    serve_thread(&host, "agent-1");
    serve_terminals(&host, "agent-1", vec![command_terminal(None)], cx);
    assert!(bound("chat-side-header", cx));
    click_settle("background-pill", cx);
    click_settle("terminal-row-7", cx);
    assert!(bound("terminal-window-7", cx));
    assert!(bound("chat-side-header", cx), "the agent stays beneath it");
    click_settle("terminal-window-leave", cx);
    assert!(!bound("terminal-window-7", cx));
    assert!(bound("chat-side-header", cx));
}

#[gpui::test]
fn phone_message_index_jumps_and_returns_to_the_reading_position(cx: &mut TestAppContext) {
    let _g = locale();
    let (shell, host, cx, reading) = mount_lead_scrolled(cx);
    click_settle("thread-message-directory", cx);
    let answer = |query: &str| {
        host.drain_observed();
        let id = host
            .observed
            .borrow()
            .iter()
            .find_map(|line| match &line.payload {
                ClientPayload::Query(tcode_protocol::Query::ThreadMessages {
                    session_id,
                    query: asked,
                }) if session_id == "thread-1" && asked == query => Some(line.id),
                _ => None,
            })
            .expect("the index of the open thread");
        let messages = (0..24)
            .map(|i| tcode_protocol::MessageMark {
                number: i + 1,
                turn: i,
                entry_id: format!("message-{i}"),
                text: format!("Keep reading position {i} ").repeat(4),
                ts: None,
                attachments: 0,
            })
            .filter(|mark| mark.text.contains(query))
            .collect();
        answer_query(
            &host,
            id,
            Ok(tcode_protocol::QueryResponse::ThreadMessages(messages)),
        );
    };
    answer("");
    settle(cx);
    click_settle("directory-search", cx);
    cx.simulate_input("position 2");
    cx.executor().advance_clock(Duration::from_millis(200));
    draw(cx);
    answer("position 2");
    settle(cx);
    assert!(bounds("message-mark-3", cx).right() <= px(WIDTH));
    click_settle("message-mark-3", cx);
    let chat = shell.read_with(cx, |s, cx| s.column.as_ref().unwrap().chat(cx));
    let viewport = chat
        .read_with(cx, |c, _| c.timeline())
        .read_with(cx, |c, _| c.capture_viewport().unwrap());
    let landed = bounds("user-bubble-message-2", cx);
    assert!(landed.top() >= viewport.top() && landed.bottom() < viewport.bottom());
    click_settle("return-to-reading", cx);
    reading.assert_kept(cx);
    assert!(!bound("return-to-reading", cx));
}

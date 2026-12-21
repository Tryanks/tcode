use super::*;
use tcode_core::project::{CutOff, CutOffCause, CutOffWaiting};
use tcode_core::session::cut_off_prompt;
use tcode_protocol::test_support::cmd;

fn restore(id: &str) -> Command {
    Command::RestoreCutOff {
        session_ids: vec![id.into()],
    }
}

fn dismiss(id: &str) -> Command {
    Command::DismissCutOff {
        session_ids: vec![id.into()],
    }
}

fn cut_off(cx: &TestAppContext, id: &str) -> Option<CutOff> {
    cx.seen().session(id).unwrap().cut_off.clone()
}

fn queued(cx: &TestAppContext, id: &str) -> Vec<String> {
    let status = cx.seen().status(id);
    let texts = status.queued_messages.iter().map(|m| m.text.clone());
    texts.collect()
}

#[test]
fn a_turn_the_last_run_left_open_is_interrupted_and_cut_off_at_the_next_start() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-cut-off-sweep-test");
    for id in ["asking", "finished"] {
        stored_thread(
            &store,
            id,
            ProviderKind::Codex,
            &store.root().join(id),
            |_| {},
        );
        store
            .append_event(id, 5, &ev::turn_started("turn"))
            .unwrap();
    }
    store
        .append_event("asking", 7, &ev::approval("ask", "rm -r build", &[]))
        .unwrap();
    store
        .append_event("finished", 5, &completed_turn("turn"))
        .unwrap();

    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    assert_eq!(
        cut_off(cx, "asking"),
        Some(CutOff {
            at: 7,
            cause: CutOffCause::Unclean,
            waiting: Some(CutOffWaiting::Approval),
            background_only: false,
            unsent: false,
            continues_natively: false,
        })
    );
    assert_eq!(cut_off(cx, "finished"), None);
    state.open(cx, "asking");
    let last = cx.seen().records("asking").last().unwrap();
    assert_eq!(last.ts, Some(7));
    assert!(matches!(
        &last.event,
        AgentEvent::TurnCompleted { turn_id, status: TurnStatus::Interrupted, .. } if turn_id == "turn"
    ));
    assert_eq!(providers.count(), 0, "only a person restores a thread");

    state.cmd_ok(cx, dismiss("asking"));
    assert_eq!(cut_off(cx, "asking"), None);
}

#[test]
fn stopping_threads_answers_once_their_providers_have_closed() {
    let cx = &mut TestAppContext::default();
    let (_store, state, _providers, played) =
        played_thread(cx, "tcode-suspend-test", "thread", ProviderKind::Codex);
    state.subscribe(cx, Topic::Index);
    let request = 9_000_001;
    state.dispatch_command(
        cx,
        request,
        Command::SuspendThreads {
            cause: CutOffCause::Restart,
        },
    );
    let answered = |cx: &mut TestAppContext| {
        cx.drain_outgoing()
            .iter()
            .any(|message| matches!(message, HostMessage::Ack { id, .. } if *id == request))
    };
    assert!(matches!(played.next_command(cx), SessionCommand::Suspend));
    played.play([ev::assistant("last", "What it had by then")]);
    cx.run_until_seen(|view| {
        has_record(
            view,
            "thread",
            |event| matches!(event, AgentEvent::ItemCompleted(item) if item.id == "last"),
        )
    });
    cx.run_until_parked();
    assert!(!answered(cx));

    played.play([AgentEvent::SessionClosed { reason: None }]);
    cx.run_until_sent(|message| {
        matches!(message, HostMessage::Ack { id, .. } if *id == request).then_some(())
    });
    assert_eq!(
        cut_off(cx, "thread").map(|cut_off| cut_off.cause),
        Some(CutOffCause::Restart)
    );
}

#[test]
fn restoring_a_thread_sends_one_visible_message_ahead_of_what_was_queued() {
    let store = TestStore::new("tcode-restore-test");
    stored_thread(
        &store,
        "thread",
        ProviderKind::Codex,
        &store.root().join("thread"),
        |_| {},
    );
    {
        let cx = &mut TestAppContext::default();
        let (state, providers) = played_host(cx, &store);
        first_turn(&state, cx, &providers, "thread", 0);
        state.send(cx, "thread", "And then this");
        state.cmd_ok(cx, Command::ShutdownAllAndFlush);
    }

    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    state.open(cx, "thread");
    let was = cut_off(cx, "thread").unwrap();
    assert_eq!(was.cause, CutOffCause::Quit);
    assert_eq!(queued(cx, "thread"), ["And then this"]);
    assert_eq!(cx.seen().activity("thread").unwrap().held_messages, 1);
    assert_eq!(providers.count(), 0);

    state.cmd_ok(cx, restore("thread"));
    let played = providers.started(cx, 0);
    let (delivery_id, text) = played.next_turn(cx);
    assert_eq!(text, cut_off_prompt(&was));
    assert_eq!(cut_off(cx, "thread"), Some(was));
    played.play([
        AgentEvent::TurnAccepted { delivery_id },
        ev::turn_started("restored"),
    ]);
    cx.run_until_seen(|view| view.session("thread").unwrap().cut_off.is_none());
    assert!(
        cx.seen()
            .records("thread")
            .iter()
            .any(|record| record.origin == Some(MessageOrigin::Server)
                && matches!(&record.event, AgentEvent::ItemCompleted(ThreadItem {
                    content: ItemContent::UserMessage { text: shown, .. }, ..
                }) if *shown == text))
    );
    played.play([completed_turn("restored")]);
    assert_eq!(played.next_turn(cx).1, "And then this");
}

#[test]
fn a_provider_that_declines_to_continue_its_turn_gets_the_message_instead() {
    let store = TestStore::new("tcode-native-restore-test");
    let was = CutOff {
        at: 5,
        cause: CutOffCause::Quit,
        waiting: None,
        background_only: false,
        unsent: false,
        continues_natively: true,
    };
    stored_thread(
        &store,
        "thread",
        ProviderKind::ClaudeCode,
        &store.root().join("thread"),
        |meta| {
            meta.resume_cursor = Some(native("session"));
            meta.cut_off = Some(was.clone());
        },
    );
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &store);
    state.cmd_ok(cx, restore("thread"));
    let played = providers.started(cx, 0);
    assert!(played.options.continue_cut_off);
    state.open(cx, "thread");
    played.fence(cx, "thread");
    assert!(next_command(&played.commands).is_err());
    played.play([AgentEvent::ContinuationDeclined]);
    assert_eq!(played.next_turn(cx).1, cut_off_prompt(&was));
}

#[test]
fn a_scheduled_message_is_sent_at_its_time_by_the_next_run() {
    let store = TestStore::new("tcode-schedule-restart-test");
    stored_thread(
        &store,
        "thread",
        ProviderKind::Codex,
        &store.root().join("thread"),
        |_| {},
    );
    {
        let cx = &mut TestAppContext::default();
        let (state, _) = played_host(cx, &store);
        state.open(cx, "thread");
        let due = tcode_protocol::TurnDue::AfterSecs(3_600);
        state.cmd_ok(cx, cmd::schedule("thread", "Check the build", due));
        state.cmd_ok(cx, Command::ShutdownAllAndFlush);
    }

    let cx = &mut TestAppContext::default();
    let (_state, providers) = played_host(cx, &store);
    cx.run_until_parked();
    assert_eq!(providers.count(), 0);
    cx.clock.advance(Duration::from_secs(3_600));
    assert_eq!(providers.started(cx, 0).next_turn(cx).1, "Check the build");
}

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
            continues_on_restart: false,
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
        continues_on_restart: false,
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

fn promised(cx: &TestAppContext, id: &str) -> Option<bool> {
    cut_off(cx, id).map(|cut_off| cut_off.continues_on_restart)
}

fn stopped_at_work_with_the_setting_on(store: &TestStore) -> CutOff {
    stored_thread(
        store,
        "thread",
        ProviderKind::Codex,
        &store.root().join("thread"),
        |_| {},
    );
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, store);
    state.subscribe(cx, Topic::Index);
    state.patch(cx, SettingsPatch::ContinueOnRestart(true));
    first_turn(&state, cx, &providers, "thread", 0);
    state.cmd_ok(cx, Command::ShutdownAllAndFlush);
    cut_off(cx, "thread").unwrap()
}

#[test]
fn a_thread_stopped_at_work_is_continued_by_the_next_host_itself_when_the_setting_is_on() {
    let store = TestStore::new("tcode-continue-on-restart-test");
    let was = stopped_at_work_with_the_setting_on(&store);

    let cx = &mut TestAppContext::default();
    let (_state, providers) = played_host(cx, &store);
    assert_eq!(
        providers.started(cx, 0).next_turn(cx).1,
        cut_off_prompt(&was)
    );
}

#[test]
fn clients_are_told_the_host_continues_a_thread_at_the_stop_and_after_the_next_start() {
    let store = TestStore::new("tcode-continue-promise-test");
    assert!(stopped_at_work_with_the_setting_on(&store).continues_on_restart);

    let cx = &mut TestAppContext::default();
    let (state, _providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    assert_eq!(promised(cx, "thread"), Some(true));
}

#[test]
fn a_thread_cut_off_before_the_setting_was_on_is_left_for_a_person() {
    let store = TestStore::new("tcode-continue-older-mark-test");
    store.save_settings(&Settings {
        continue_on_restart: true,
        ..Settings::default()
    });
    stored_thread(
        &store,
        "thread",
        ProviderKind::Codex,
        &store.root().join("thread"),
        |meta| {
            meta.cut_off = Some(CutOff {
                at: 5,
                cause: CutOffCause::Quit,
                waiting: None,
                background_only: false,
                unsent: false,
                continues_natively: false,
                continues_on_restart: false,
            });
        },
    );
    let cx = &mut TestAppContext::default();
    let (state, _providers) = played_host(cx, &store);
    state.open(cx, "thread");
    assert!(queued(cx, "thread").is_empty());
}

fn a_continued_thread_dies_again(store: &TestStore, its_turn_ended: bool) {
    stored_thread(
        store,
        "thread",
        ProviderKind::Codex,
        &store.root().join("thread"),
        |_| {},
    );
    {
        let cx = &mut TestAppContext::default();
        let (state, providers) = played_host(cx, store);
        state.patch(cx, SettingsPatch::ContinueOnRestart(true));
        first_turn(&state, cx, &providers, "thread", 0);
    }
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, store);
    state.open(cx, "thread");
    let played = providers.started(cx, 0);
    played.start_turn(cx, "continued");
    cx.run_until_seen(|view| view.status("thread").running_turn.is_some());
    if its_turn_ended {
        played.play([completed_turn("continued")]);
        cx.run_until_seen(|view| view.status("thread").running_turn.is_none());
        state.send(cx, "thread", "Next");
        played.start_turn(cx, "next");
        cx.run_until_seen(|view| view.status("thread").running_turn.is_some());
    }
}

#[test]
fn a_thread_that_died_again_before_its_continued_turn_ended_waits_for_a_person() {
    let store = TestStore::new("tcode-continue-trial-test");
    a_continued_thread_dies_again(&store, false);

    let cx = &mut TestAppContext::default();
    let (state, _providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    assert_eq!(promised(cx, "thread"), Some(false));
}

#[test]
fn a_thread_whose_continued_turn_ended_is_continued_again_after_the_next_death() {
    let store = TestStore::new("tcode-continue-trial-over-test");
    a_continued_thread_dies_again(&store, true);

    let cx = &mut TestAppContext::default();
    let (state, _providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    assert_eq!(promised(cx, "thread"), Some(true));
}

#[test]
fn a_turn_that_ran_in_a_space_is_left_for_a_person() {
    let store = TestStore::new("tcode-continue-space-test");
    stored_thread(
        &store,
        "thread",
        ProviderKind::Codex,
        &store.root().join("thread"),
        |meta| meta.project_id = Some("project".into()),
    );
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, &store);
    state.subscribe(cx, Topic::Index);
    state.patch(cx, SettingsPatch::ContinueOnRestart(true));
    state.open(cx, "thread");
    let member = tcode_protocol::Principal::Space {
        policy_revision: 1,
        space_id: "space".into(),
        space_name: "Shared".into(),
        project_ids: vec!["project".into()],
        device_id: "phone".into(),
        device_name: "Phone".into(),
        policy: tcode_protocol::SpacePolicy::unrestricted(),
    };
    state
        .command_as(cx, member, cmd::send("thread", "Go"))
        .unwrap();
    providers.started(cx, 0).start_turn(cx, "turn");
    cx.run_until_seen(|view| view.status("thread").running_turn.is_some());
    state.cmd_ok(cx, Command::ShutdownAllAndFlush);
    assert_eq!(promised(cx, "thread"), Some(false));
}

fn a_message_arrives_while_the_host_is_stopping(store: &TestStore, draft: bool) -> String {
    stored_thread(
        store,
        "thread",
        ProviderKind::Codex,
        &store.root().join("thread"),
        |_| {},
    );
    let cx = &mut TestAppContext::default();
    let (state, providers) = played_host(cx, store);
    let played = first_turn(&state, cx, &providers, "thread", 0);
    let target = if draft {
        state.update(cx, |state, cx| {
            state.start_draft("project".into(), store.root().join("draft"), cx)
        });
        state.read(|state| state.selected.clone().unwrap())
    } else {
        "thread".to_owned()
    };
    let (stop, message) = (9_000_001, 9_000_002);
    state.dispatch_command(
        cx,
        stop,
        Command::SuspendThreads {
            cause: CutOffCause::Restart,
        },
    );
    state.deliver_keyed(cx, message, "its-key", cmd::send(&target, "Too late"));
    played.play([AgentEvent::SessionClosed { reason: None }]);
    let (_, sent) = cx.run_until_sent(|sent| {
        matches!(sent, HostMessage::Ack { id, .. } if *id == stop).then_some(())
    });
    assert_eq!(
        sent.iter()
            .any(|sent| matches!(sent, HostMessage::Ack { id, .. } if *id == message)),
        draft
    );
    target
}

#[test]
fn a_message_that_arrives_while_the_host_is_stopping_is_neither_answered_nor_kept() {
    let store = TestStore::new("tcode-message-at-stop-test");
    a_message_arrives_while_the_host_is_stopping(&store, false);

    let cx = &mut TestAppContext::default();
    let (state, _providers) = played_host(cx, &store);
    state.open(cx, "thread");
    assert!(queued(cx, "thread").is_empty());
}

#[test]
fn the_first_message_of_a_draft_is_kept_though_the_host_is_stopping() {
    let store = TestStore::new("tcode-draft-message-at-stop-test");
    let draft = a_message_arrives_while_the_host_is_stopping(&store, true);

    let cx = &mut TestAppContext::default();
    let (state, _providers) = played_host(cx, &store);
    state.open(cx, &draft);
    assert_eq!(queued(cx, &draft), ["Too late"]);
}

#[test]
fn a_queued_message_and_an_unanswered_steer_keep_their_delivery_keys_in_the_next_run() {
    let store = TestStore::new("tcode-queue-key-restart-test");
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
        let played = first_turn(&state, cx, &providers, "thread", 0);
        state
            .command_keyed(cx, "steer-key", cmd::steer("thread", "Look here first"))
            .unwrap();
        played.next_steer(cx);
        state
            .command_keyed(cx, "send-key", cmd::send("thread", "And then this"))
            .unwrap();
    }

    let cx = &mut TestAppContext::default();
    let (state, _providers) = played_host(cx, &store);
    state.open(cx, "thread");
    let kept: Vec<_> = cx
        .seen()
        .status("thread")
        .queued_messages
        .iter()
        .map(|message| (message.text.as_str(), message.delivery_key.as_deref()))
        .collect();
    assert_eq!(
        kept,
        [
            ("Look here first", Some("steer-key")),
            ("And then this", Some("send-key")),
        ]
    );
}

#[test]
fn the_next_host_runs_the_threads_whose_wakes_are_still_to_come_without_sending_them_anything() {
    let store = TestStore::new("tcode-wakes-restart-test");
    let cx = &mut TestAppContext::default();
    let now = cx.now_secs() * 1000;
    let thread = |id: &str, next_at: u64, settled: bool, ends_with_process: bool| {
        stored_thread(
            &store,
            id,
            ProviderKind::ClaudeCode,
            &store.root().join(id),
            |meta| {
                meta.resume_cursor = Some(agent::ResumeCursor(serde_json::json!("session")));
                meta.settled_at = settled.then_some(1);
                meta.scheduled_wakes = vec![agent::ScheduledWake {
                    id: "wake".into(),
                    schedule: "0 9 * * *".into(),
                    prompt: "Check the build".into(),
                    recurring: false,
                    next_at: Some(next_at),
                    ends_with_process,
                }];
            },
        );
    };
    thread("waiting", now + 3_600_000, false, false);
    thread("missed", now - 1, false, false);
    thread("settled", now + 3_600_000, true, false);
    thread("looping", now + 3_600_000, false, true);

    let (state, providers) = played_host(cx, &store);
    let provider = providers.started(cx, 0);
    assert_eq!(provider.options.cwd, store.root().join("waiting"));
    state.open(cx, "waiting");
    provider.fence(cx, "waiting");
    assert!(next_command(&provider.commands).is_err());
    assert_eq!(providers.count(), 1);

    provider.play([
        AgentEvent::WokenOnSchedule {
            prompt: "Check the build".into(),
        },
        AgentEvent::SessionStarted {
            provider_session_id: "session".into(),
            resume: agent::ResumeCursor(serde_json::json!("session")),
            model: None,
        },
        ev::turn_started("woken"),
    ]);
    cx.run_until_seen(|view| view.status("waiting").running_turn.is_some());
    assert_eq!(cx.seen().timeline("waiting").turns.len(), 1);
    assert_eq!(cx.seen().status("waiting").scheduled_wakes.len(), 1);
}

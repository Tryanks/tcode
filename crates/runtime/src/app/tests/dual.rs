use agent::{
    ApprovalKind, ApprovalOption, ApprovalOptionKind, DualRole, ProviderKind::*, RewindMode,
};
use tcode_core::collaboration::{Collaboration, CollaborationKind, CollaborationMember, ModelRef};

use super::*;

const ID: &str = "pair";

struct Duo {
    _store: TestStore,
    state: TestEntity,
    providers: Providers,
}

fn model(provider: ProviderKind, model: &str) -> ModelRef {
    ModelRef {
        provider,
        profile_id: None,
        model: model.into(),
    }
}

impl Duo {
    fn new(cx: &mut TestAppContext, name: &str) -> Self {
        let store = TestStore::new(name);
        let mut settings = Settings::default();
        settings.control.enabled = false;
        settings.collaborations = vec![Collaboration {
            id: "duo".into(),
            name: "Duo".into(),
            kind: Some(CollaborationKind::Dual),
            lead: model(ClaudeCode, "claude-opus-5-5"),
            lead_effort: Some("high".into()),
            lead_mandate: String::new(),
            members: vec![CollaborationMember {
                id: "m".into(),
                model: model(Codex, "gpt-5"),
                mandate: String::new(),
                efforts: vec!["low".into()],
            }],
            favorite: false,
        }];
        store.save_settings(&settings);
        let project = Project::from_root(store.root().join("thread"));
        store.upsert_project(&project).unwrap();
        stored_thread(&store, ID, ClaudeCode, &project.root, |meta| {
            meta.project_id = Some(project.id.clone());
        });
        let (state, providers) = controlled_host(cx, &store);
        state.subscribe(cx, Topic::Index);
        state.open(cx, ID);
        state.cmd_ok(
            cx,
            Command::SetActiveCollaboration {
                session_id: ID.into(),
                collaboration_id: "duo".into(),
            },
        );
        Self {
            _store: store,
            state,
            providers,
        }
    }

    fn play_turn(&self, cx: &mut TestAppContext, seat: &Played, name: &str) -> String {
        self.open_turn(cx, seat, name).1
    }

    fn open_turn(&self, cx: &mut TestAppContext, seat: &Played, name: &str) -> (u64, String) {
        let (delivery_id, text) = seat.next_turn(cx);
        let session = match seat.provider {
            Codex => "codex-native",
            _ => "claude-native",
        };
        seat.play([
            AgentEvent::SessionStarted {
                provider_session_id: session.into(),
                resume: native(session),
                model: None,
            },
            AgentEvent::TurnAccepted { delivery_id },
            ev::turn_started(name),
            AgentEvent::TurnCheckpoint {
                turn_id: name.into(),
                checkpoint_id: format!("before-{name}"),
            },
            ev::assistant(&format!("{name}-says"), &format!("answer of {name}")),
        ]);
        cx.run_until_seen(|view| {
            let said = format!("{name}-says");
            view.timeline(ID)
                .entries
                .iter()
                .any(|entry| entry.id == said)
                && view.activity(ID).is_some_and(|activity| activity.working)
        });
        (delivery_id, text)
    }

    fn hand_over(&self, cx: &mut TestAppContext, seat: &Played, note: &str) {
        seat.control(cx, "hand_over", serde_json::json!({ "note": note }))
            .expect("the thread's own tool answers with Control off");
    }

    fn role(&self, cx: &TestAppContext) -> DualRole {
        cx.seen().status(ID).dual.as_ref().unwrap().role
    }

    fn idle(&self, cx: &mut TestAppContext) {
        cx.run_until_seen(|view| view.activity(ID).is_some_and(|activity| !activity.working));
    }
}

fn has(text: &str, said: &[&str], unsaid: &[&str]) {
    for part in said {
        assert!(text.contains(part), "missing {part:?} in {text}");
    }
    for part in unsaid {
        assert!(!text.contains(part), "unexpected {part:?} in {text}");
    }
}

#[test]
fn each_model_keeps_its_session_and_reads_what_it_missed_once() {
    let cx = &mut TestAppContext::default();
    let duo = Duo::new(cx, "tcode-dual-turns-test");
    duo.state.send(cx, ID, "build the thing");
    let lead = duo.providers.started(cx, 0);
    assert_eq!(lead.provider, ClaudeCode);
    assert_eq!(duo.play_turn(cx, &lead, "plan"), "build the thing");
    duo.hand_over(cx, &lead, "steps: one, two");
    assert_eq!(duo.providers.count(), 1);
    lead.play([completed_turn("plan")]);

    let executor = duo.providers.started(cx, 1);
    assert_eq!(executor.provider, Codex);
    has(
        &duo.play_turn(cx, &executor, "work"),
        &["build the thing", "answer of plan", "steps: one, two"],
        &[],
    );
    assert_eq!(duo.role(cx), DualRole::Executor);
    executor.play([completed_turn("work")]);

    has(
        &duo.play_turn(cx, &lead, "check"),
        &["answer of work"],
        &["build the thing", "answer of plan"],
    );
    assert_eq!(duo.role(cx), DualRole::Lead);
    lead.play([completed_turn("check")]);
    duo.idle(cx);

    duo.state.send(cx, ID, "one more");
    assert_eq!(duo.play_turn(cx, &lead, "more"), "one more");
    duo.hand_over(cx, &lead, "step three");
    lead.play([completed_turn("more")]);
    has(
        &duo.play_turn(cx, &executor, "third"),
        &[
            "answer of check",
            "one more",
            "answer of more",
            "step three",
        ],
        &["answer of plan", "answer of work"],
    );
    assert_eq!(duo.providers.count(), 2);
}

#[test]
fn stopping_ends_the_work_instead_of_passing_it_on() {
    let cx = &mut TestAppContext::default();
    let duo = Duo::new(cx, "tcode-dual-stop-test");
    let stop = |cx: &mut TestAppContext| {
        duo.state.cmd_ok(
            cx,
            Command::Interrupt {
                session_id: ID.into(),
            },
        );
    };
    duo.state.send(cx, ID, "build the thing");
    let lead = duo.providers.started(cx, 0);
    duo.play_turn(cx, &lead, "plan");
    duo.hand_over(cx, &lead, "go");
    stop(cx);
    assert!(matches!(lead.next_command(cx), SessionCommand::Interrupt));
    lead.play([turn_completed("plan", TurnStatus::Interrupted)]);
    duo.idle(cx);
    assert_eq!((duo.providers.count(), duo.role(cx)), (1, DualRole::Lead));

    duo.state.send(cx, ID, "now go");
    duo.play_turn(cx, &lead, "again");
    duo.hand_over(cx, &lead, "go");
    duo.providers.hold();
    lead.play([completed_turn("again")]);
    let executor = duo.providers.started(cx, 1);
    stop(cx);
    duo.providers.let_go();
    duo.idle(cx);
    assert!(executor.commands.is_empty());

    duo.state.send(cx, ID, "never mind");
    assert_eq!(duo.play_turn(cx, &lead, "last"), "never mind");
}

#[test]
fn a_turn_the_waiting_model_starts_by_itself_is_stopped_before_the_other_goes_on() {
    let cx = &mut TestAppContext::default();
    let duo = Duo::new(cx, "tcode-dual-stray-test");
    duo.state.send(cx, ID, "build the thing");
    let lead = duo.providers.started(cx, 0);
    duo.play_turn(cx, &lead, "plan");
    duo.hand_over(cx, &lead, "go");
    lead.play([completed_turn("plan")]);
    let executor = duo.providers.started(cx, 1);
    duo.play_turn(cx, &executor, "work");
    lead.play([
        ev::turn_started("stray"),
        ev::assistant("stray-says", "talking over the other"),
    ]);
    assert!(matches!(lead.next_command(cx), SessionCommand::Interrupt));
    executor.play([completed_turn("work")]);
    executor.fence(cx, ID);
    assert!(lead.commands.is_empty());
    lead.play([turn_completed("stray", TurnStatus::Interrupted)]);
    has(
        &duo.play_turn(cx, &lead, "check"),
        &["answer of work"],
        &["talking over the other"],
    );
}

fn helper(status: ItemStatus) -> ThreadItem {
    item::subagent("helper", None, "general", "look around", status)
}

impl Duo {
    fn leaves_a_helper_running(cx: &mut TestAppContext, name: &str) -> (Self, Played, Played) {
        let duo = Self::new(cx, name);
        duo.state.send(cx, ID, "build the thing");
        let lead = duo.providers.started(cx, 0);
        duo.play_turn(cx, &lead, "plan");
        duo.hand_over(cx, &lead, "go");
        lead.play([completed_turn("plan")]);
        let executor = duo.providers.started(cx, 1);
        duo.play_turn(cx, &executor, "work");
        executor.play([
            AgentEvent::ItemStarted(helper(ItemStatus::InProgress)),
            completed_turn("work"),
        ]);
        executor.fence(cx, ID);
        assert!(lead.commands.is_empty());
        assert_eq!(duo.role(cx), DualRole::Executor);
        (duo, lead, executor)
    }
}

fn crashed(cx: &mut TestAppContext, seat: &Played, reason: Option<&str>) {
    seat.play([AgentEvent::SessionClosed {
        reason: reason.map(str::to_owned),
    }]);
    cx.run_until(|state| matches!(state.resident(ID).unwrap().runtime, Runtime::Idle));
}

#[test]
fn the_work_goes_back_once_what_the_executor_started_has_ended() {
    let cx = &mut TestAppContext::default();
    let (duo, lead, executor) = Duo::leaves_a_helper_running(cx, "tcode-dual-helper-test");
    executor.play([AgentEvent::ItemUpdated(helper(ItemStatus::Completed))]);
    has(
        &duo.play_turn(cx, &lead, "check"),
        &["answer of work", "look around"],
        &["still running"],
    );
}

impl Duo {
    fn waits_for_a_subagent(cx: &mut TestAppContext, name: &str) -> (Self, Played, Played, Played) {
        let duo = Self::new(cx, name);
        duo.state.patch(cx, SettingsPatch::ControlEnabled(true));
        duo.state.send(cx, ID, "build the thing");
        let lead = duo.providers.started(cx, 0);
        duo.play_turn(cx, &lead, "plan");
        duo.hand_over(cx, &lead, "go");
        lead.play([completed_turn("plan")]);
        let executor = duo.providers.started(cx, 1);
        duo.play_turn(cx, &executor, "work");
        let start = serde_json::json!({ "subagent": true, "provider": "codex", "message": "look around", "request_id": "one" });
        executor.control(cx, "start_thread", start).unwrap();
        let child = duo.providers.started(cx, 2);
        child.start_turn(cx, "looking");
        executor.play([completed_turn("work")]);
        executor.fence(cx, ID);
        assert!(lead.commands.is_empty());
        (duo, lead, executor, child)
    }
}

#[test]
fn a_dual_thread_does_not_hand_over_while_its_command_runs() {
    let cx = &mut TestAppContext::default();
    let duo = Duo::new(cx, "tcode-dual-command-test");
    duo.state.patch(cx, SettingsPatch::ControlEnabled(true));
    duo.state.send(cx, ID, "build the thing");
    let lead = duo.providers.started(cx, 0);
    duo.play_turn(cx, &lead, "plan");
    duo.hand_over(cx, &lead, "go");
    lead.play([completed_turn("plan")]);
    let executor = duo.providers.started(cx, 1);
    duo.play_turn(cx, &executor, "work");
    let terminals = super::terminal_plugin::Agent::new(ID, &executor);
    let command = terminals.run_until_told_to_end(cx);
    executor.play([completed_turn("work")]);
    executor.fence(cx, ID);
    assert!(lead.commands.is_empty());

    let exit = terminals.tell_to_end(cx, command);
    assert_eq!(duo.play_turn(cx, &executor, "rest"), exit);
    executor.play([completed_turn("rest")]);
    has(
        &duo.play_turn(cx, &lead, "check"),
        &["answer of work", "answer of rest"],
        &[],
    );
}

#[test]
fn a_subagents_report_goes_to_the_executor_before_the_work_goes_back() {
    let cx = &mut TestAppContext::default();
    let (duo, lead, executor, child) =
        Duo::waits_for_a_subagent(cx, "tcode-dual-subagent-report-test");
    child.play([
        report_result_event("report", "found it"),
        completed_turn("looking"),
    ]);
    has(&duo.play_turn(cx, &executor, "rest"), &["found it"], &[]);
    executor.play([completed_turn("rest")]);
    has(
        &duo.play_turn(cx, &lead, "check"),
        &["answer of work", "found it", "answer of rest"],
        &[],
    );
}

#[test]
fn a_subagent_that_was_stopped_holds_the_work_no_longer() {
    let cx = &mut TestAppContext::default();
    let (duo, lead, executor, child) =
        Duo::waits_for_a_subagent(cx, "tcode-dual-subagent-stopped-test");
    child.play([turn_completed("looking", TurnStatus::Interrupted)]);
    has(&duo.play_turn(cx, &lead, "check"), &["answer of work"], &[]);
    assert!(executor.commands.is_empty());
}

#[test]
fn a_crash_of_the_executor_passes_nothing_on() {
    let cx = &mut TestAppContext::default();
    let (duo, lead, executor) = Duo::leaves_a_helper_running(cx, "tcode-dual-crash-test");
    crashed(cx, &executor, Some("killed"));
    assert!(lead.commands.is_empty());
    duo.state.send(cx, ID, "what happened?");
    duo.play_turn(cx, &lead, "look");
    assert_eq!(duo.providers.count(), 2);
}

#[test]
fn a_hand_over_waits_for_the_other_models_helper_until_that_model_is_gone() {
    let cx = &mut TestAppContext::default();
    let (duo, crashing, executor) = Duo::leaves_a_helper_running(cx, "tcode-dual-gone-test");
    duo.state.send(cx, ID, "hold on");
    duo.play_turn(cx, &crashing, "wait");
    crashing.play([completed_turn("wait")]);
    crashed(cx, &crashing, None);
    duo.state.send(cx, ID, "still there?");
    let lead = duo.providers.started(cx, 2);
    duo.play_turn(cx, &lead, "look");
    let hand_over = |cx: &mut TestAppContext| {
        lead.control(cx, "hand_over", serde_json::json!({ "note": "go on" }))
            .map(|answer| answer.to_string())
    };
    let refused = hand_over(cx);
    assert!(format!("{refused:?}").contains("refused"), "{refused:?}");
    executor.play([AgentEvent::SessionClosed { reason: None }]);
    cx.run_until_seen(|view| {
        let helpers = &view.status(ID).native_subagents;
        helpers
            .iter()
            .all(|helper| helper.status == ItemStatus::Interrupted)
    });
    let accepted = hand_over(cx);
    assert!(!format!("{accepted:?}").contains("refused"), "{accepted:?}");
    lead.play([completed_turn("look")]);
    let again = duo.providers.started(cx, 3);
    duo.play_turn(cx, &again, "more");
}

fn asks_leave(id: &str, tool: &str) -> AgentEvent {
    AgentEvent::ApprovalRequested(agent::ApprovalRequest::new(
        id,
        None,
        ApprovalKind::ToolUse {
            name: tool.into(),
            detail: "hand_over".into(),
            input: serde_json::Value::Null,
        },
        vec![
            ApprovalOption::new("yes", "Allow", ApprovalOptionKind::AllowOnce),
            ApprovalOption::new("no", "Deny", ApprovalOptionKind::RejectOnce),
        ],
    ))
}

#[test]
fn a_helper_of_the_waiting_model_is_answered_in_its_own_process() {
    let cx = &mut TestAppContext::default();
    let (duo, lead, executor) = Duo::leaves_a_helper_running(cx, "tcode-dual-asking-test");
    let asks = |cx: &mut TestAppContext, seat: &Played, id: &str, open: usize| {
        seat.play([asks_leave(id, "Bash")]);
        cx.run_until_seen(|view| view.status(ID).pending_approvals.len() == open);
        let shown = &cx.seen().status(ID).pending_approvals;
        shown[open - 1].id.clone()
    };
    let before = asks(cx, &executor, "1", 1);
    duo.state.send(cx, ID, "hold on");
    duo.play_turn(cx, &lead, "wait");
    let after = asks(cx, &executor, "2", 2);
    let of_lead = asks(cx, &lead, "2", 3);
    for (shown, seat, asked) in [
        (before, &executor, "1"),
        (of_lead, &lead, "2"),
        (after, &executor, "2"),
    ] {
        duo.state.cmd_ok(
            cx,
            Command::RespondApproval {
                session_id: ID.into(),
                request_id: shown,
                decision: agent::ApprovalDecision::Option("yes".into()),
            },
        );
        let answer = seat.next_command(cx);
        assert!(
            matches!(&answer, SessionCommand::RespondApproval { request_id, .. } if request_id == asked),
            "{answer:?}"
        );
    }
}

impl Duo {
    fn worked(cx: &mut TestAppContext, name: &str) -> (Self, Played, Played) {
        let duo = Self::new(cx, name);
        duo.state.send(cx, ID, "first");
        let lead = duo.providers.started(cx, 0);
        duo.play_turn(cx, &lead, "lead-1");
        lead.play([completed_turn("lead-1")]);
        duo.idle(cx);
        duo.state.send(cx, ID, "second");
        duo.play_turn(cx, &lead, "lead-2");
        duo.hand_over(cx, &lead, "go");
        lead.play([completed_turn("lead-2")]);
        let executor = duo.providers.started(cx, 1);
        duo.play_turn(cx, &executor, "exec-1");
        executor.play([completed_turn("exec-1")]);
        duo.play_turn(cx, &lead, "lead-3");
        lead.play([completed_turn("lead-3")]);
        duo.idle(cx);
        (duo, lead, executor)
    }

    fn rewind(&self, cx: &mut TestAppContext, turn: usize) {
        self.state.cmd_ok(
            cx,
            Command::RewindTurn {
                session_id: ID.into(),
                turn,
                mode: RewindMode::Conversation,
                client_id: Some("desk".into()),
                steer: None,
                checkpoint_id: None,
            },
        );
    }
}

fn rewound(checkpoint_id: &str) -> AgentEvent {
    AgentEvent::RewindCompleted {
        checkpoint_id: checkpoint_id.into(),
        mode: RewindMode::Conversation,
        prefill: None,
        prefill_attachments: Vec::new(),
        later_history: agent::LaterHistory::Truncated,
        files: None,
        incomplete: None,
        undo_token: None,
    }
}

#[test]
fn a_rewind_takes_both_models_back() {
    let cx = &mut TestAppContext::default();
    let (duo, lead, executor) = Duo::worked(cx, "tcode-dual-rewind-test");
    duo.rewind(cx, 1);
    let asked = lead.next_command(cx);
    assert!(
        matches!(&asked, SessionCommand::Rewind { checkpoint_id, last_message, .. } if checkpoint_id == "before-lead-2" && last_message.as_deref() == Some("before-lead-3")),
        "{asked:?}"
    );
    lead.play([rewound("before-lead-2")]);
    assert!(matches!(
        executor.next_command(cx),
        SessionCommand::Shutdown
    ));

    duo.state.send(cx, ID, "another second");
    assert_eq!(duo.play_turn(cx, &lead, "lead-4"), "another second");
    duo.hand_over(cx, &lead, "go again");
    lead.play([completed_turn("lead-4")]);
    let afresh = duo.providers.started(cx, 2);
    assert_eq!((afresh.provider, &afresh.options.resume), (Codex, &None));
    has(
        &duo.play_turn(cx, &afresh, "exec-2"),
        &["first", "answer of lead-1", "another second", "go again"],
        &["answer of lead-2", "answer of exec-1", "answer of lead-3"],
    );
}

#[test]
fn a_rewind_while_the_other_works_stops_it_and_reaches_the_model_asked_there() {
    let cx = &mut TestAppContext::default();
    let duo = Duo::new(cx, "tcode-dual-rewind-running-test");
    duo.state.send(cx, ID, "first");
    let lead = duo.providers.started(cx, 0);
    duo.play_turn(cx, &lead, "lead-1");
    lead.play([completed_turn("lead-1")]);
    duo.idle(cx);
    duo.state.send(cx, ID, "second");
    duo.play_turn(cx, &lead, "lead-2");
    duo.hand_over(cx, &lead, "go");
    lead.play([completed_turn("lead-2")]);
    let executor = duo.providers.started(cx, 1);
    duo.play_turn(cx, &executor, "exec-1");
    duo.state.send(cx, ID, "while it works");
    duo.rewind(cx, 1);
    let again = duo.providers.started(cx, 2);
    assert_eq!(
        (again.provider, again.options.resume.clone()),
        (ClaudeCode, Some(native("claude-native")))
    );
    let asked = again.next_command(cx);
    assert!(
        matches!(&asked, SessionCommand::Rewind { checkpoint_id, .. } if checkpoint_id == "before-lead-2"),
        "{asked:?}"
    );
    again.play([rewound("before-lead-2")]);
    cx.run_until(|state| state.rewind_requests.is_empty());
    duo.state.send(cx, ID, "another second");
    assert_eq!(duo.play_turn(cx, &again, "lead-3"), "another second");
}

#[test]
fn a_model_the_scheme_brings_in_keeps_the_permission_and_joins_afresh_again_after_a_rewind() {
    let cx = &mut TestAppContext::default();
    let (duo, lead, executor) = Duo::worked(cx, "tcode-dual-rewind-joined-test");
    set_option(
        &duo.state,
        cx,
        ID,
        "permissionMode",
        "bypassPermissions".into(),
    );
    for (seat, allowed) in [(&lead, "bypassPermissions"), (&executor, "full_access")] {
        let told = seat.next_command(cx);
        assert!(
            matches!(&told, SessionCommand::SetOption { value, .. } if value == allowed),
            "{told:?}"
        );
    }
    let mut scheme = duo
        .state
        .read(|state| state.settings.collaborations[0].clone());
    scheme.lead = model(OpenCode, "openai/gpt-5");
    duo.state.cmd_ok(
        cx,
        Command::PatchSettings {
            patch: SettingsPatch::SaveCollaboration(scheme),
        },
    );
    duo.state.send(cx, ID, "third");
    let joined = duo.providers.started(cx, 2);
    assert_eq!(joined.provider, OpenCode);
    assert!(
        joined
            .options
            .option_selections
            .iter()
            .any(|chosen| chosen.id == "permission_mode" && chosen.value == "auto"),
        "{:?}",
        joined.options.option_selections
    );
    let known = [
        "first",
        "answer of lead-2",
        "answer of exec-1",
        "answer of lead-3",
    ];
    has(&duo.play_turn(cx, &joined, "new-1"), &known, &[]);
    joined.play([completed_turn("new-1")]);
    duo.idle(cx);

    duo.rewind(cx, 4);
    assert!(matches!(joined.next_command(cx), SessionCommand::Shutdown));
    duo.idle(cx);
    duo.state.send(cx, ID, "third again");
    let again = duo.providers.started(cx, 3);
    assert_eq!((again.provider, &again.options.resume), (OpenCode, &None));
    has(
        &duo.play_turn(cx, &again, "new-2"),
        &known,
        &["answer of new-1"],
    );
}

#[test]
fn a_fork_continues_the_session_of_the_model_that_worked_there() {
    let cx = &mut TestAppContext::default();
    let (duo, _lead, _executor) = Duo::worked(cx, "tcode-dual-fork-test");
    let fork = |cx: &mut TestAppContext, turn: usize, checkpoint: &str| {
        let answer = duo.state.cmd_ok(
            cx,
            Command::ForkThread {
                id: ID.into(),
                at: Some(tcode_protocol::ForkAt {
                    turn,
                    checkpoint_id: Some(checkpoint.into()),
                }),
            },
        );
        let id = extract!(answer, CommandResponse::SessionId(Some(id)) => id);
        duo.state.read(|state| state.find_meta(&id).unwrap())
    };
    let of_lead = fork(cx, 1, "before-lead-2");
    assert_eq!(of_lead.provider, ClaudeCode);
    assert_eq!(
        (of_lead.resume_cursor, of_lead.pending_fork, of_lead.dual),
        (
            Some(native("claude-native")),
            Some(agent::ForkPoint::Before {
                checkpoint_id: "before-lead-3".into()
            }),
            None
        )
    );
    let of_executor = fork(cx, 2, "before-exec-1");
    assert_eq!(of_executor.provider, Codex);
    assert_eq!(
        (of_executor.resume_cursor, of_executor.pending_fork),
        (Some(native("codex-native")), Some(agent::ForkPoint::Tail))
    );
}

#[test]
fn only_the_hand_over_itself_goes_ahead_without_asking() {
    let cx = &mut TestAppContext::default();
    let duo = Duo::new(cx, "tcode-dual-approval-test");
    duo.state.send(cx, ID, "build the thing");
    let lead = duo.providers.started(cx, 0);
    duo.play_turn(cx, &lead, "plan");
    lead.play([asks_leave("asked", "mcp__other__hand_over")]);
    cx.run_until_seen(|view| !view.status(ID).pending_approvals.is_empty());
    lead.play([asks_leave("own", "mcp__tcode_control__hand_over")]);
    let answer = lead.next_command(cx);
    assert!(
        matches!(&answer, SessionCommand::RespondApproval { request_id, .. } if request_id == "own"),
        "{answer:?}"
    );
    assert!(lead.commands.is_empty());
}

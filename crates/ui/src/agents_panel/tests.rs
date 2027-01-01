use crate::test_frames::TestPage;
use agent::{
    ProviderKind,
    test_support::{ev, item},
};
use tcode_core::project::SessionMeta;
use tcode_protocol::{
    IndexSnapshot, ServerEvent, Topic,
    test_support::{session_activity, session_snapshot, session_topic},
};

use super::Agents;
use crate::store::{WorkspaceAttachment, WorkspaceStore};
use crate::test_client::ScriptedHost;
use crate::test_frames::{draw, draw_settled, resize_phone};

fn thread_meta_p(provider: ProviderKind, id: &str, parent: Option<&str>) -> SessionMeta {
    let mut meta = SessionMeta::new(provider, "/project".into(), None);
    meta.id = id.into();
    meta.title = id.into();
    meta.parent_session_id = parent.map(str::to_owned);
    meta
}

fn host_with_index(cx: &mut TestPage, index: IndexSnapshot) -> ScriptedHost {
    let host = ScriptedHost::manual(WorkspaceAttachment::Local, cx);
    host.push(Topic::Index, ServerEvent::IndexSnapshot(index));
    host.poll();
    host
}

fn child_activity(
    execution: tcode_core::settlement::AgentExecution,
    delivery: tcode_core::settlement::AgentDelivery,
    report: tcode_core::settlement::AgentReport,
    approval: bool,
    latest_activity: Option<tcode_core::session::LatestActivity>,
) -> tcode_protocol::SessionActivity {
    tcode_protocol::SessionActivity {
        agent: Some(tcode_protocol::AgentStatus {
            execution,
            delivery,
            report,
            run_started_at: None,
            run_completed_at: None,
        }),
        working: approval || latest_activity.is_some(),
        turn_running: approval || latest_activity.is_some(),
        waiting_for_approval: approval,
        latest_activity,
        ..session_activity()
    }
}

#[test]
fn the_summary_counts_each_row_by_the_state_the_row_shows() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::store::SubThreadState;
    use tcode_core::project::WorktreeInfo;
    use tcode_core::settlement::{AgentDelivery, AgentExecution, AgentReport};

    let thread = |id: &str, parent: Option<&str>| thread_meta_p(ProviderKind::Codex, id, parent);
    let mut settled = thread("settled", Some("lead"));
    settled.settled_at = Some(1);
    let mut asking = thread("asking", Some("lead"));
    asking.model = Some("gpt-6".into());
    asking.worktree = Some(WorktreeInfo {
        root_project_path: "/project".into(),
        base: "main".into(),
        branch: "tcode/asking".into(),
    });
    let mut index = IndexSnapshot {
        projects: Vec::new(),
        sessions: vec![
            thread("lead", None),
            settled,
            asking,
            thread("worker", Some("lead")),
            thread("reported", Some("lead")),
            thread("stalled", Some("lead")),
        ],
        summary: Default::default(),
    };
    for (id, execution, delivery, report, approval) in [
        (
            "asking",
            AgentExecution::Waiting,
            AgentDelivery::Running,
            AgentReport::Expected,
            true,
        ),
        (
            "worker",
            AgentExecution::Working,
            AgentDelivery::Running,
            AgentReport::Expected,
            false,
        ),
        (
            "reported",
            AgentExecution::Finished,
            AgentDelivery::AwaitingSettle,
            AgentReport::Reported,
            false,
        ),
        (
            "stalled",
            AgentExecution::Finished,
            AgentDelivery::Running,
            AgentReport::Expected,
            false,
        ),
    ] {
        index.summary.activity.insert(
            id.into(),
            child_activity(execution, delivery, report, approval, None),
        );
    }
    let host = host_with_index(cx, index);
    let mut driver = crate::store::tests::LocalHostDriver::from_link(host.link.clone());
    driver.wait_until(cx, "child status", |cx| {
        host.store.read_with(cx, |store, _| {
            ["asking", "worker", "reported", "stalled"]
                .iter()
                .all(|id| store.agent_status(id).is_some())
        })
    });

    host.store.read_with(cx, |store, cx| {
        let agents = Agents::of(store, "lead", cx);
        let mut lines = agents.lines();
        lines.sort_by(|a, b| a.key.cmp(&b.key));
        assert_eq!(
            lines
                .iter()
                .map(|line| (line.key.as_str(), line.state, line.settle.clone()))
                .collect::<Vec<_>>(),
            [
                ("asking", SubThreadState::NeedsApproval, None),
                (
                    "reported",
                    SubThreadState::Reported,
                    Some(super::Settle::Here("reported".into()))
                ),
                (
                    "stalled",
                    SubThreadState::Stalled,
                    Some(super::Settle::Here("stalled".into()))
                ),
                ("worker", SubThreadState::Working, None),
            ]
        );
        assert_eq!(lines[0].model.as_deref(), Some("gpt-6"));
        assert_eq!(lines[0].branch.as_deref(), Some("tcode/asking"));
        let counted = |state: &str| {
            crate::tr!(
                "agents.summary_state",
                count = 1,
                state = crate::tr!(state).as_ref()
            )
            .into_owned()
        };
        assert_eq!(
            agents.summary(),
            Some(
                [
                    "agents.state_needs_approval",
                    "agents.state_working",
                    "agents.state_reported",
                    "agents.state_stalled",
                ]
                .map(counted)
                .join(" · ")
            )
        );
    });
    host.link.close();
}

#[test]
fn a_running_agents_activity_gives_way_to_its_result() {
    let cx = &mut crate::test_frames::TestPage::new();
    use agent::ItemStatus;
    use tcode_core::session::LatestActivity;
    use tcode_core::settlement::{AgentDelivery, AgentExecution, AgentReport};
    use tcode_protocol::SessionActivity;
    let host = ScriptedHost::manual(WorkspaceAttachment::Local, cx);
    let thread = |id: &str, parent: Option<&str>| thread_meta_p(ProviderKind::Codex, id, parent);
    let mut mirror = thread("mirror", Some("lead"));
    mirror.native_subagent = Some("spawn".into());
    let activity = |ex, del, rep, act| child_activity(ex, del, rep, false, act);
    let command = LatestActivity::Command {
        text: "cargo test".into(),
    };
    let mut index = IndexSnapshot {
        sessions: vec![thread("lead", None), thread("worker", Some("lead")), mirror],
        projects: vec![],
        summary: Default::default(),
    };
    index.summary.activity.insert(
        "worker".into(),
        activity(
            AgentExecution::Working,
            AgentDelivery::Running,
            AgentReport::Expected,
            Some(command.clone()),
        ),
    );
    index.summary.activity.insert(
        "mirror".into(),
        SessionActivity {
            working: true,
            turn_running: true,
            latest_activity: Some(LatestActivity::Thinking),
            ..session_activity()
        },
    );
    host.push(Topic::Index, ServerEvent::IndexSnapshot(index));
    host.poll();
    let mut driver = crate::store::tests::LocalHostDriver::from_link(host.link.clone());
    let store = host.store.clone();
    driver.wait_until(cx, "child status", |cx| {
        store.read_with(cx, |store, _| store.agent_status("worker").is_some())
    });
    store.update(cx, |store, cx| store.show_alone("lead".into(), cx));

    let spawn = |status, summary: Option<&str>| {
        let mut s = item::subagent("spawn", None, "explore", "Survey", status);
        if let agent::ItemContent::Subagent { summary: s_out, .. } = &mut s.content {
            *s_out = summary.map(str::to_owned);
        }
        s
    };
    let records = vec![
        ev::turn_started("turn").into(),
        ev::started(spawn(ItemStatus::InProgress, Some("Partway"))).into(),
    ];
    host.push(session_topic("lead"), session_snapshot(records, 1));
    let lines_of = |store: &WorkspaceStore, cx: &crate::session::ClientUi| {
        let lines = Agents::of(store, "lead", cx)
            .with_results(store, "lead", cx)
            .lines();
        let line = |key: &str| {
            let line = lines.iter().find(|line| line.key == key).unwrap();
            (line.activity.clone(), line.preview.clone())
        };
        [line("worker"), line("spawn")]
    };
    driver.wait_until(cx, "the lead's transcript", |cx| {
        store.read_with(cx, |store, cx| {
            lines_of(store, cx)[1].0 == Some(LatestActivity::Thinking)
        })
    });
    assert_eq!(
        store.read_with(cx, |store, cx| lines_of(store, cx)),
        [
            (Some(command), None),
            (Some(LatestActivity::Thinking), None)
        ]
    );
    assert_eq!(
        store.read_with(cx, |store, cx| Agents::of(store, "lead", cx).summary()),
        Some(
            crate::tr!(
                "agents.summary_state",
                count = 2,
                state = crate::tr!("agents.state_working").as_ref()
            )
            .into_owned()
        ),
    );

    let (_, cx) = cx.mount(|window, cx| {
        let panel = cx.model(|cx| super::AgentsPanel::new(store.clone(), Some("lead".into()), cx));
        crate::overlay::Root::new(panel, window, cx)
    });
    cx.update(|_, cx| cx.set_reduce_motion(true));
    resize_phone(cx);
    assert!(cx.bounds("agent-activity-worker").is_some());
    assert!(cx.bounds("agent-activity-spawn").is_some());

    let callback = format!(
        "{} reported.\nThe tests pass.",
        tcode_core::notice::callback_header("worker", None, "worker")
    );
    host.push(
        session_topic("lead"),
        ServerEvent::SessionEvent(
            ev::completed(spawn(ItemStatus::Completed, Some("Surveyed"))).into(),
        ),
    );
    host.push(
        session_topic("lead"),
        ServerEvent::SessionEvent(ev::user("callback", &callback).into()),
    );
    host.push(
        Topic::Index,
        ServerEvent::IndexActivitiesChanged {
            upserts: [(
                "worker".to_owned(),
                activity(
                    AgentExecution::Finished,
                    AgentDelivery::AwaitingSettle,
                    AgentReport::Reported,
                    None,
                ),
            )]
            .into(),
            removed: vec![],
        },
    );
    driver.wait_until(cx, "the agents to settle", |cx| {
        store.read_with(cx, |store, cx| lines_of(store, cx)[0].1.is_some())
    });
    assert_eq!(
        store.read_with(cx, |store, cx| lines_of(store, cx)),
        [
            (None, Some("The tests pass.".to_owned())),
            (None, Some("Surveyed".to_owned()))
        ]
    );
    draw(cx);
    assert!(cx.bounds("agent-activity-worker").is_none());
    assert!(cx.bounds("agent-activity-spawn").is_none());
    host.link.close();
}

#[test]
fn settle_all_button_sends_the_lead_command() {
    let cx = &mut crate::test_frames::TestPage::new();
    use tcode_core::settlement::{AgentDelivery, AgentExecution, AgentReport};
    use tcode_protocol::Command;
    let thread = |id: &str, parent: Option<&str>| thread_meta_p(ProviderKind::Codex, id, parent);
    let mut index = IndexSnapshot {
        sessions: vec![thread("lead", None), thread("finished", Some("lead"))],
        projects: vec![],
        summary: Default::default(),
    };
    index.summary.activity.insert(
        "finished".into(),
        child_activity(
            AgentExecution::Finished,
            AgentDelivery::AwaitingSettle,
            AgentReport::Reported,
            false,
            None,
        ),
    );
    let host = host_with_index(cx, index);
    let mut driver = crate::store::tests::LocalHostDriver::from_link(host.link.clone());
    let store = host.store.clone();
    driver.wait_until(cx, "child status", |cx| {
        store.read_with(cx, |store, _| store.agent_status("finished").is_some())
    });
    store.update(cx, |store, cx| store.show_alone("lead".into(), cx));
    let (_, cx) = cx.mount(|window, cx| {
        let panel = cx.model(|cx| super::AgentsPanel::new(store.clone(), Some("lead".into()), cx));
        crate::overlay::Root::new(panel, window, cx)
    });
    resize_phone(cx);
    draw_settled(cx);
    let button = cx
        .bounds("agents-settle-all")
        .expect("settle-all button is drawn");
    cx.click_at(button.center(), fuju::Modifiers::default());
    let mut commands = Vec::new();
    driver.wait_until(cx, "settle-all command", |_| {
        commands.extend(host.commands().into_iter().map(|(_, c)| c));
        commands
            .iter()
            .any(|command| matches!(command, Command::SettleChildren { .. }))
    });
    assert_eq!(
        commands
            .into_iter()
            .filter(|command| matches!(command, Command::SettleChildren { .. }))
            .collect::<Vec<_>>(),
        vec![Command::SettleChildren {
            session_id: "lead".into()
        }]
    );
    host.link.close();
}

#[test]
fn native_subagents_outside_loaded_history_window_stay_visible_and_do_not_duplicate() {
    let cx = &mut crate::test_frames::TestPage::new();
    use crate::store::SubThreadState;
    use agent::ItemStatus;
    use tcode_protocol::NativeSubagentStatus;

    let thread = |id: &str, parent: Option<&str>, native: Option<&str>| {
        let mut meta = thread_meta_p(ProviderKind::ClaudeCode, id, parent);
        meta.native_subagent = native.map(str::to_owned);
        meta
    };
    let host = host_with_index(
        cx,
        IndexSnapshot {
            sessions: vec![
                thread("lead", None, None),
                thread("mirror_early", Some("lead"), Some("spawn_early")),
                thread("mirror_recent", Some("lead"), Some("spawn_recent")),
            ],
            projects: vec![],
            summary: Default::default(),
        },
    );
    let mut driver = crate::store::tests::LocalHostDriver::from_link(host.link.clone());
    let store = host.store.clone();
    store.update(cx, |store, cx| store.show_alone("lead".into(), cx));

    let mut status = crate::store::tests::draft_status();
    status.session_id = "lead".into();
    status.provider = ProviderKind::ClaudeCode;
    status.draft = false;
    status.native_subagents = vec![
        NativeSubagentStatus {
            item_id: "spawn_early".into(),
            agent_type: "Explore".into(),
            description: "Earlier background worker".into(),
            status: ItemStatus::InProgress,
            background: true,
            preview: None,
            model: Some("claude-sonnet".into()),
            effort: None,
            started_at: Some(1_000),
            ended_at: None,
            run: None,
            place: None,
            progress: None,
        },
        NativeSubagentStatus {
            item_id: "spawn_recent".into(),
            agent_type: "Explore".into(),
            description: "Recent finished worker".into(),
            status: ItemStatus::Completed,
            background: false,
            preview: Some("Done".into()),
            model: None,
            effort: None,
            started_at: Some(2_000),
            ended_at: None,
            run: None,
            place: None,
            progress: None,
        },
    ];
    let mut recent_spawn = item::subagent(
        "spawn_recent",
        None,
        "Explore",
        "Recent finished worker",
        ItemStatus::Completed,
    );
    if let agent::ItemContent::Subagent { summary, .. } = &mut recent_spawn.content {
        *summary = Some("Done".into());
    }
    host.seed_status(status);
    host.push(
        session_topic("lead"),
        ServerEvent::SessionSnapshot {
            total: 100,
            total_turns: 10,
            truncated: true,
            from: 98,
            end: 100,
            records: vec![
                ev::turn_started("turn-9").into(),
                ev::completed(recent_spawn.clone()).into(),
            ],
        },
    );
    driver.wait_until(cx, "lead status and tail page", |cx| {
        store.read_with(cx, |store, cx| {
            store
                .session_status_for(Some("lead"), cx)
                .is_some_and(|s| s.native_subagents.len() == 2)
        })
    });

    let assert_consistent = |cx: &mut TestPage| {
        store.read_with(cx, |store, cx| {
            let agents = Agents::of(store, "lead", cx);
            assert_eq!(agents.count(), 2);
            assert_eq!(
                agents.summary(),
                Some(
                    crate::tr!(
                        "agents.summary_state",
                        count = 1,
                        state = crate::tr!("agents.state_background").as_ref()
                    )
                    .into_owned()
                ),
            );
            let lines = agents.lines();
            assert_eq!(
                lines.iter().map(|l| l.key.as_str()).collect::<Vec<_>>(),
                vec!["spawn_early", "spawn_recent"]
            );
            assert_eq!(lines[0].state, SubThreadState::Background);
            assert_eq!(lines[0].open.as_deref(), Some("mirror_early"));
            assert_eq!(lines[1].state, SubThreadState::Completed);
            assert_eq!(lines[1].preview.as_deref(), Some("Done"));
        });
    };
    assert_consistent(cx);

    let mut early_spawn = item::subagent(
        "spawn_early",
        None,
        "Explore",
        "Earlier background worker",
        ItemStatus::InProgress,
    );
    if let agent::ItemContent::Subagent { model, .. } = &mut early_spawn.content {
        *model = Some("claude-sonnet".into());
    }
    host.push(
        session_topic("lead"),
        session_snapshot(
            vec![
                ev::turn_started("turn-0").into(),
                ev::started(early_spawn).into(),
                agent::AgentEvent::ItemBackgrounded {
                    item_id: "spawn_early".into(),
                    parent_item_id: None,
                }
                .into(),
                ev::turn_started("turn-9").into(),
                ev::completed(recent_spawn).into(),
            ],
            10,
        ),
    );
    driver.wait_until(cx, "full history loaded", |cx| {
        store.read_with(cx, |store, cx| {
            store
                .with_entries_for(Some("lead"), |timeline| timeline.entries.len(), cx)
                .is_some_and(|n| n >= 2)
        })
    });
    assert_consistent(cx);
    host.link.close();
}

#[test]
fn a_runs_agents_are_grouped_under_it_and_counted_as_agents() {
    let cx = &mut crate::test_frames::TestPage::new();
    use super::{Listed, RunFolds};
    use agent::{ItemStatus, RunPlace};

    let in_phase = |phase| RunPlace {
        phase: Some(phase),
        ..Default::default()
    };
    let events = vec![
        ev::turn_started("t1"),
        ev::started(item::workflow_run("done", &["Dust"], ItemStatus::Completed)),
        ev::completed(item::run_agent(
            "done",
            1,
            "attic",
            ItemStatus::Completed,
            in_phase(1),
        )),
        ev::started(item::subagent(
            "plain",
            None,
            "Explore",
            "find the broom",
            ItemStatus::InProgress,
        )),
        ev::started(item::workflow_run(
            "live",
            &["Dust", "Polish"],
            ItemStatus::InProgress,
        )),
    ];
    let dusted = (1..=8).map(|index| {
        ev::completed(item::run_agent(
            "live",
            index,
            &format!("shelf {index}"),
            ItemStatus::Completed,
            in_phase(1),
        ))
    });
    let polishing = ev::started(item::run_agent(
        "live",
        9,
        "shelf 9",
        ItemStatus::InProgress,
        in_phase(2),
    ));
    let events = events
        .into_iter()
        .chain(dusted)
        .chain([polishing])
        .collect();
    let agents = |store: &WorkspaceStore, cx: &crate::session::ClientUi| {
        Agents::of(store, &store.sole_thread().expect("the lead is shown"), cx)
    };
    let thread =
        crate::chat::tests::running_thread(cx, events, |store, cx| agents(store, cx).count() == 11);

    thread.store.read_with(cx, |store, cx| {
        let agents = agents(store, cx);
        let listed = |folds: &RunFolds| -> Vec<String> {
            agents
                .grouped(folds)
                .into_iter()
                .map(|line| match line {
                    Listed::Agent(agent, _) => agent.key,
                    Listed::Run(run, _) => run.key,
                    Listed::Phase(phase, _) => phase.key,
                })
                .collect()
        };
        let mut folds = RunFolds::default();
        assert_eq!(
            listed(&folds),
            ["live", "live/1", "live/2", "live:9", "plain", "done"],
            "a large run opens only the phases at work"
        );
        folds.set("live/1".into(), true);
        folds.set("live/2".into(), false);
        assert_eq!(
            listed(&folds),
            [
                "live", "live/1", "live:1", "live:2", "live:3", "live:4", "live:5", "live:6",
                "live:7", "live:8", "live/2", "plain", "done"
            ]
        );
        folds.set("live".into(), false);
        folds.set("done".into(), true);
        assert_eq!(
            listed(&folds),
            ["live", "plain", "done", "done/1", "done:1"]
        );
    });
}

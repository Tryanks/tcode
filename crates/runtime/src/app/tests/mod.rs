use super::test_support::*;
use super::*;
use super::{active_session::*, events::*, orchestrate::*, providers::*};

use agent::test_support::{ev, item};
use tcode_core::notice::CHILD_REPORT_REMINDER;
use tcode_core::project::ChildExpectation;
use tcode_core::settings::{SettingsPatch, ThemeMode};
use tcode_core::test_support::stored;
use tcode_protocol::{BackgroundTaskStatus, Command, CommandResponse, HostMessage, Subscription};

fn published_activity(
    cx: &mut TestAppContext,
    thread: &str,
) -> Vec<Option<tcode_core::session::LatestActivity>> {
    cx.drain_outgoing()
        .into_iter()
        .filter_map(|message| match message {
            HostMessage::Event(envelope) => match envelope.event {
                ServerEvent::IndexActivitiesChanged { mut upserts, .. } => upserts
                    .remove(thread)
                    .map(|activity| activity.latest_activity),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn has_record(view: &ClientView, id: &str, matches: impl Fn(&AgentEvent) -> bool) -> bool {
    view.records(id).iter().any(|record| matches(&record.event))
}

fn turn_completed(turn_id: &str, status: TurnStatus) -> AgentEvent {
    ev::turn_end(turn_id, status)
}

fn is_turn_end(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::TurnCompleted { .. })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum MirrorEnd {
    SubagentCompleted,
    ParentTurnThenSubagentCompleted,
    SessionClosed,
}

fn assert_native_mirror_turn_lifecycle(
    cx: &mut TestAppContext,
    state: &TestEntity,
    providers: &Providers,
    launch: usize,
    evict: bool,
    late: bool,
    end: MirrorEnd,
) {
    let parent = native_mirror_parent(evict, late, end);
    let parent = parent.as_str();
    let provider = first_turn(state, cx, providers, parent, launch);
    provider.play([native_mirror_parent_item(ItemStatus::InProgress)]);
    let mirror_of = |view: &ClientView| {
        view.sessions()
            .find(|meta| {
                meta.native_subagent.is_some() && meta.parent_session_id.as_deref() == Some(parent)
            })
            .map(|meta| meta.id.clone())
    };
    cx.run_until_seen(|view| mirror_of(view).is_some());
    let mirror_id = mirror_of(cx.seen()).unwrap();
    for i in 0..3 {
        if evict && i == 1 {
            state.open(cx, &mirror_id);
            cx.run_until_seen(|view| view.timeline(&mirror_id).entries.len() == 1);
            cx.clock.advance(Duration::from_secs(1));
            state.leave(cx, &mirror_id);
            for filler in NATIVE_MIRROR_FILLERS {
                cx.clock.advance(Duration::from_secs(1));
                state.open(cx, filler);
                state.leave(cx, filler);
            }
        }
        provider.play([native_mirror_child_item(i)]);
    }
    match end {
        MirrorEnd::SubagentCompleted => {
            provider.play([native_mirror_parent_item(ItemStatus::Completed)]);
        }
        MirrorEnd::ParentTurnThenSubagentCompleted => {
            provider.play([turn_completed("turn", TurnStatus::Completed)]);
            cx.run_until_seen(|view| has_record(view, parent, is_turn_end));
            if !evict {
                assert!(cx.seen().activity(&mirror_id).unwrap().turn_running);
            }
            provider.play([
                native_mirror_child_item(3),
                native_mirror_parent_item(ItemStatus::Completed),
            ]);
        }
        MirrorEnd::SessionClosed => {
            provider.play([AgentEvent::SessionClosed { reason: None }]);
        }
    }
    if late {
        provider.play([native_mirror_child_item(4)]);
    }
    if end == MirrorEnd::SessionClosed {
        cx.run_until_seen(|view| {
            has_record(view, parent, |event| {
                matches!(event, AgentEvent::SessionClosed { .. })
            })
        });
    } else {
        provider.fence(cx, parent);
    }

    let expected_items =
        3 + usize::from(end == MirrorEnd::ParentTurnThenSubagentCompleted) + usize::from(late);
    let expected_status = if end == MirrorEnd::SessionClosed {
        TurnStatus::Interrupted
    } else {
        TurnStatus::Completed
    };
    state.open(cx, &mirror_id);
    let (mut open, mut boundaries, mut items) = (false, 0, 0);
    for stored in cx.seen().records(&mirror_id) {
        match &stored.event {
            AgentEvent::TurnStarted { .. } => {
                assert!(!open);
                open = true;
                boundaries += 1;
            }
            AgentEvent::TurnCompleted { status, .. } => {
                assert!(open);
                assert_eq!(*status, expected_status);
                open = false;
                boundaries += 1;
            }
            AgentEvent::ItemCompleted(_) => items += 1,
            _ => {}
        }
    }
    assert!(!open, "persisted mirror boundaries must balance");
    assert_eq!(boundaries, 2, "exactly one turn, never a zero-length one");
    assert_eq!(items, expected_items);
    let timeline = cx.seen().timeline(&mirror_id);
    assert!(!timeline.turn_running);
    assert_eq!(timeline.turns.len(), 1);
    let turn = &timeline.turns[0];
    assert!(!turn.running && turn.start_ts.is_some() && turn.end_ts.is_some());
    assert_eq!(turn.status, Some(expected_status));
    assert!(!cx.seen().status(&mirror_id).activity.working);
    state.leave(cx, &mirror_id);
}

const NATIVE_MIRROR_FILLERS: [&str; MAX_IDLE_REPLAY_RESIDENTS] =
    ["visited-1", "visited-2", "visited-3", "visited-4"];

fn native_mirror_parent(evict: bool, late: bool, end: MirrorEnd) -> String {
    format!("parent-{evict}-{late}-{end:?}")
}

fn native_mirror_parent_item(status: ItemStatus) -> AgentEvent {
    let it = item::subagent("spawn-1", None, "explorer", "Inspect routing", status);
    if status == ItemStatus::InProgress {
        ev::started(it)
    } else {
        ev::completed(it)
    }
}

fn native_mirror_child_item(i: usize) -> AgentEvent {
    ev::completed(item::with_parent(
        item::assistant(&format!("child-{i}"), &format!("answer {i}")),
        "spawn-1",
    ))
}

fn subagent_item(
    id: &str,
    parent_item_id: Option<&str>,
    agent_type: &str,
    description: &str,
    status: ItemStatus,
) -> ThreadItem {
    item::subagent(id, parent_item_id, agent_type, description, status)
}

struct Fleet {
    state: TestEntity,
    providers: Providers,
    lead: Played,
    children: HashMap<String, Played>,
    root: PathBuf,
}

impl Fleet {
    fn new(
        cx: &mut TestAppContext,
        store: &SessionStore,
        provider: ProviderKind,
        children: &[&str],
        edit: impl Fn(&mut SessionMeta),
    ) -> Self {
        let root = store.root().clone();
        stored_thread(store, "parent", provider, &root.join("parent"), &edit);
        for child in children {
            stored_thread(store, child, provider, &root.join(child), |meta| {
                meta.parent_session_id = Some("parent".into());
                edit(meta);
            });
        }
        let (state, providers) = controlled_host(cx, store);
        state.subscribe(cx, Topic::Index);
        let lead = first_turn(&state, cx, &providers, "parent", 0);
        let mut fleet = Self {
            state,
            providers,
            lead,
            children: HashMap::new(),
            root,
        };
        if !children.is_empty() {
            let sent = fleet.dispatch(cx, children, "Do your part");
            for child in children {
                fleet.state.open(cx, child);
                let played = fleet.providers.started_in(cx, &fleet.root.join(child));
                played.start_turn(cx, "turn-1");
                cx.run_until_seen(|view| view.status(child).running_turn.is_some());
                fleet.children.insert(child.to_string(), played);
            }
            assert!(
                sent["results"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|result| result["outcome"] == "applied"),
                "{sent}"
            );
        }
        fleet
    }

    fn child(&self, id: &str) -> &Played {
        &self.children[id]
    }

    fn dispatch(
        &self,
        cx: &mut TestAppContext,
        children: &[&str],
        text: &str,
    ) -> serde_json::Value {
        self.lead
            .control(
                cx,
                "send_message",
                serde_json::json!({"thread_ids": children, "text": text, "mode": "queue"}),
            )
            .unwrap()
    }

    fn callbacks(&self, cx: &mut TestAppContext, children: &[&str]) -> Vec<String> {
        for child in children {
            self.child(child).fence(cx, child);
        }
        cx.run_until_parked();
        std::iter::from_fn(|| next_command(&self.lead.commands).ok())
            .map(|command| match command {
                SessionCommand::Steer { text, .. } => text,
                other => panic!("the lead was sent {other:?}"),
            })
            .collect()
    }

    fn report(&self, cx: &TestAppContext, child: &str) -> tcode_core::settlement::AgentReport {
        cx.seen().activity(child).unwrap().agent.unwrap().report
    }
}

fn report_result_event(id: &str, text: &str) -> AgentEvent {
    ev::completed(item::tool(
        id,
        "mcp__tcode_control__report_result",
        serde_json::json!({ "text": text }),
        Some("{\"ok\":true}"),
        ItemStatus::Completed,
    ))
}

fn completed_turn(turn_id: &str) -> AgentEvent {
    ev::turn_done(turn_id)
}

fn played_thread(
    cx: &mut TestAppContext,
    name: &str,
    id: &str,
    provider: ProviderKind,
) -> (TestStore, TestEntity, Providers, Played) {
    let store = TestStore::new(name);
    stored_thread(&store, id, provider, &store.root().join("thread"), |_| {});
    let (state, providers) = played_host(cx, &store);
    let played = first_turn(&state, cx, &providers, id, 0);
    (store, state, providers, played)
}

fn set_option(
    state: &TestEntity,
    cx: &mut TestAppContext,
    session_id: &str,
    id: &str,
    value: serde_json::Value,
) {
    state
        .command(
            cx,
            Command::SetActiveOption {
                session_id: session_id.into(),
                id: id.into(),
                value: Some(value),
            },
        )
        .unwrap();
}

const HANDED: &str = "handed-over";

fn native(session: &str) -> agent::ResumeCursor {
    agent::ResumeCursor(serde_json::json!({ "session_id": session }))
}

fn codex_effort() -> agent::OptionSelection {
    agent::OptionSelection {
        id: "effort".into(),
        value: "high".into(),
    }
}

fn handed_over(cx: &mut TestAppContext, test_store: &TestStore) -> (TestEntity, Providers) {
    stored_thread(
        test_store,
        HANDED,
        ProviderKind::Codex,
        &test_store.root().join("thread"),
        |meta| {
            meta.model = Some("gpt-5".into());
            meta.option_selections = vec![codex_effort()];
        },
    );
    let (state, providers) = played_host(cx, test_store);
    state.open(cx, HANDED);
    let turn = |cx: &mut TestAppContext, played: &Played, name: &str| {
        played.start_turn(cx, &format!("{name}-turn"));
        played.play([
            AgentEvent::TurnCheckpoint {
                turn_id: format!("{name}-turn"),
                checkpoint_id: name.into(),
            },
            AgentEvent::ItemCompleted(ThreadItem {
                id: format!("{name}-answer"),
                parent_item_id: None,
                content: ItemContent::AssistantMessage {
                    text: format!("answer in {name}"),
                    summarized: false,
                },
            }),
            completed_turn(&format!("{name}-turn")),
        ]);
        played.fence(cx, HANDED);
    };
    let started = |played: &Played, session: &str| {
        played.play([AgentEvent::SessionStarted {
            provider_session_id: session.into(),
            resume: native(session),
            model: None,
        }]);
    };
    state.send(cx, HANDED, "first");
    let codex = providers.started(cx, 0);
    started(&codex, "codex-native");
    turn(cx, &codex, "codex-1");
    state.send(cx, HANDED, "second");
    turn(cx, &codex, "codex-2");
    state
        .command(
            cx,
            Command::SetActiveModel {
                session_id: HANDED.into(),
                provider: ProviderKind::ClaudeCode,
                model: Some("claude-opus-5-5".into()),
                profile_id: None,
            },
        )
        .unwrap();
    state
        .command(
            cx,
            Command::ConfirmRelayAndSend {
                session_id: HANDED.into(),
                text: "third".into(),
                attachment_paths: Vec::new(),
            },
        )
        .unwrap();
    let claude = providers.started(cx, 1);
    assert_eq!(claude.provider, ProviderKind::ClaudeCode);
    started(&claude, "claude-native");
    turn(cx, &claude, "claude-1");
    (state, providers)
}

fn rewind_handed(state: &TestEntity, cx: &mut TestAppContext, turn: usize) {
    let command = serde_json::from_value(serde_json::json!({
        "type": "rewind_turn",
        "content": {
            "session_id": HANDED, "turn": turn, "mode": "conversation", "client_id": "desk",
        }
    }))
    .unwrap();
    state.command(cx, command).unwrap();
}

fn backend(cx: &TestAppContext) -> (ProviderKind, Option<String>) {
    let status = cx.seen().status(HANDED);
    (status.provider, status.requested_model.clone())
}

fn has_relay(cx: &TestAppContext) -> bool {
    cx.seen()
        .timeline(HANDED)
        .entries
        .iter()
        .any(|entry| matches!(entry.content, EntryContent::ProviderRelay { .. }))
}

type Launch = (
    SessionOptions,
    smol::channel::Receiver<SessionCommand>,
    smol::channel::Sender<AgentEvent>,
);

type Launches = Arc<std::sync::Mutex<Vec<Launch>>>;

fn recording_launcher() -> (ProviderLauncher, Launches) {
    let launches = Arc::new(std::sync::Mutex::new(Vec::<Launch>::new()));
    let recorded = launches.clone();
    let launcher = ProviderLauncher(Arc::new(move |provider, options: SessionOptions| {
        let (commands, command_rx) = smol::channel::unbounded();
        let (event_tx, events) = smol::channel::unbounded();
        recorded
            .lock()
            .unwrap()
            .push((options, command_rx, event_tx));
        Box::pin(async move {
            Ok(SessionHandle {
                provider,
                commands,
                events,
                started_anew: false,
            })
        })
    }));
    (launcher, launches)
}

fn acked(
    state: &TestEntity,
    cx: &mut TestAppContext,
    id: u64,
    command: Command,
) -> Result<CommandResponse, tcode_protocol::ProtocolError> {
    through_pipe(
        state,
        cx,
        id,
        tcode_protocol::ClientPayload::Command(command),
    )
    .into_iter()
    .find_map(|message| match message {
        HostMessage::Ack { id: acked, result } if acked == id => Some(result),
        _ => None,
    })
    .unwrap()
}

fn next_turn(
    cx: &mut TestAppContext,
    launches: &Launches,
    launch: usize,
) -> (u64, String, smol::channel::Sender<AgentEvent>) {
    loop {
        cx.run_until(|_| {
            launches
                .lock()
                .unwrap()
                .get(launch)
                .is_some_and(|launch| !launch.1.is_empty())
        });
        let launches = launches.lock().unwrap();
        let (_, commands, events) = &launches[launch];
        match next_command(commands) {
            Ok(SessionCommand::SendTurn {
                delivery_id, text, ..
            }) => return (delivery_id, text, events.clone()),
            Err(smol::channel::TryRecvError::Empty) => {}
            other => panic!("expected SendTurn, got {other:?}"),
        }
    }
}

fn next_worktree_answer(
    cx: &mut TestAppContext,
    launches: &Launches,
    launch: usize,
) -> (String, agent::WorktreeAnswer) {
    loop {
        cx.run_until(|_| !launches.lock().unwrap()[launch].1.is_empty());
        match next_command(&launches.lock().unwrap()[launch].1) {
            Ok(SessionCommand::RespondWorktree { request_id, answer }) => {
                return (request_id, answer);
            }
            Err(smol::channel::TryRecvError::Empty) => {}
            other => panic!("expected RespondWorktree, got {other:?}"),
        }
    }
}

struct AccountSwitch {
    _store: TestStore,
    state: TestEntity,
    launches: Launches,
    session_id: String,
    default_home: PathBuf,
    work_home: PathBuf,
}

const CLI_PROJECT_DIR: &str = "-tmp-release-project-3f2a";

impl AccountSwitch {
    fn new(cx: &mut TestAppContext, name: &str, on_disk: bool) -> Self {
        let store = TestStore::new(name);
        let cwd = store.root().join("release");
        let default_home = store.root().join("claude-default");
        let work_home = store.root().join("claude-work");
        std::fs::create_dir_all(&cwd).unwrap();
        let project = Project::from_root(cwd.clone());
        store.upsert_project(&project).unwrap();
        let (launcher, launches) = recording_launcher();
        let binary = Some(store.root().join("no-claude"));
        let mut host = TestClientState::new((*store).clone());
        host.set_provider_launcher(launcher);
        let builtin = host.settings.provider_mut(ProviderKind::ClaudeCode);
        builtin.home_path = Some(default_home.clone());
        builtin.binary_path = binary.clone();
        for (id, home, env) in [
            ("work", &work_home, Vec::new()),
            (
                "proxy",
                &store.root().join("claude-proxy"),
                vec![EnvVar {
                    name: "ANTHROPIC_BASE_URL".into(),
                    value: "https://llm-proxy.example/anthropic".into(),
                    sensitive: false,
                }],
            ),
        ] {
            host.settings.profiles.insert(
                id.into(),
                ProviderProfile {
                    kind: ProviderKind::ClaudeCode,
                    settings: ProviderSettings {
                        display_name: Some(id.into()),
                        env,
                        home_path: Some(home.clone()),
                        binary_path: binary.clone(),
                        ..ProviderSettings::default()
                    },
                },
            );
        }
        let state = cx.new_entity(host);

        let Ok(CommandResponse::SessionId(Some(session_id))) = acked(
            &state,
            cx,
            1,
            Command::StartDraft {
                project_id: project.id.clone(),
                cwd,
            },
        ) else {
            panic!("draft not started");
        };
        let switch = Self {
            _store: store,
            state,
            launches,
            session_id,
            default_home,
            work_home,
        };
        switch.select(cx, 2, None).unwrap();
        switch.send(cx, 3, "plan the release").unwrap();
        let (delivery_id, _, events) = next_turn(cx, &switch.launches, 0);
        if on_disk {
            let project = Path::new("projects").join(CLI_PROJECT_DIR);
            for (path, content) in [
                (
                    project.join("native-1.jsonl"),
                    "{\"turn\":1}\n{\"turn\":1,\"slug\":\"quiet-release-plan\"}\n",
                ),
                (
                    project.join("native-1/subagents/agent-a.jsonl"),
                    "{\"agent\":\"a\"}\n",
                ),
                (project.join("native-1/subagents/agent-a.meta.json"), "{}"),
                (
                    project.join("native-1/tool-results/toolu_1.txt"),
                    "release notes",
                ),
                (
                    project.join("other-session.jsonl"),
                    "{\"other\":true,\"slug\":\"other-plan\"}\n",
                ),
                ("file-history/native-1/9c1e@v1".into(), "before"),
                ("tasks/native-1/1.json".into(), "{\"subject\":\"Tag v1\"}"),
                (
                    "session-env/native-1/sessionstart-hook-0.sh".into(),
                    "export STAGE=release\n",
                ),
                ("todos/native-1-agent-native-1.json".into(), "[]"),
                ("todos/native-1-agent-a.json".into(), "[]"),
                ("plans/quiet-release-plan.md".into(), "# Release"),
                ("plans/quiet-release-plan-agent-a.md".into(), "# Notes"),
                ("tasks/other-session/1.json".into(), "{}"),
                ("todos/other-session-agent-other-session.json".into(), "[]"),
                ("plans/other-plan.md".into(), "# Other"),
            ] {
                let path = switch.default_home.join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, content).unwrap();
            }
        }
        switch.run_turn(cx, &events, delivery_id, "Tag v1 on Friday.");
        switch
    }

    fn select(
        &self,
        cx: &mut TestAppContext,
        id: u64,
        profile_id: Option<&str>,
    ) -> Result<CommandResponse, tcode_protocol::ProtocolError> {
        acked(
            &self.state,
            cx,
            id,
            Command::SetActiveModel {
                session_id: self.session_id.clone(),
                provider: ProviderKind::ClaudeCode,
                model: None,
                profile_id: profile_id.map(str::to_owned),
            },
        )
    }

    fn send(
        &self,
        cx: &mut TestAppContext,
        id: u64,
        text: &str,
    ) -> Result<CommandResponse, tcode_protocol::ProtocolError> {
        acked(
            &self.state,
            cx,
            id,
            Command::SendTurn {
                session_id: self.session_id.clone(),
                text: text.into(),
                attachment_paths: Vec::new(),
            },
        )
    }

    fn run_turn(
        &self,
        cx: &mut TestAppContext,
        events: &smol::channel::Sender<AgentEvent>,
        delivery_id: u64,
        answer: &str,
    ) {
        for event in [
            AgentEvent::SessionStarted {
                provider_session_id: "native-1".into(),
                resume: agent::ResumeCursor(serde_json::json!({ "session_id": "native-1" })),
                model: None,
            },
            AgentEvent::TurnAccepted { delivery_id },
            AgentEvent::TurnStarted {
                turn_id: format!("turn-{delivery_id}"),
            },
            AgentEvent::ItemCompleted(ThreadItem {
                id: format!("assistant-{delivery_id}"),
                parent_item_id: None,
                content: ItemContent::AssistantMessage {
                    text: answer.into(),
                    summarized: false,
                },
            }),
            AgentEvent::TurnCompleted {
                turn_id: format!("turn-{delivery_id}"),
                status: TurnStatus::Completed,
                usage: None,
            },
        ] {
            events.try_send(event).unwrap();
        }
        let session_id = self.session_id.clone();
        cx.run_until(|state| {
            state
                .resident(&session_id)
                .is_some_and(|session| !session.turn_in_flight && session.queue.is_empty())
        });
    }

    fn launched(&self, launch: usize) -> (Option<PathBuf>, Option<agent::ResumeCursor>) {
        let launches = self.launches.lock().unwrap();
        let options = &launches[launch].0;
        (options.launch_env.home.clone(), options.resume.clone())
    }

    fn relays(&self) -> Vec<Option<String>> {
        self.state.read(|state| {
            state
                .resident(&self.session_id)
                .unwrap()
                .timeline
                .entries
                .iter()
                .filter_map(|entry| match &entry.content {
                    EntryContent::ProviderRelay { prompt, .. } => Some(prompt.clone()),
                    _ => None,
                })
                .collect()
        })
    }
}

fn native_session() -> Option<agent::ResumeCursor> {
    Some(agent::ResumeCursor(
        serde_json::json!({ "session_id": "native-1" }),
    ))
}

fn settings_scene(
    cx: &mut TestAppContext,
    store: &SessionStore,
    id: &str,
    background: usize,
    chosen: &str,
) -> (TestEntity, Providers, Played) {
    stored_thread(
        store,
        id,
        ProviderKind::ClaudeCode,
        &store.root().join(id),
        |meta| {
            meta.model = Some("claude-opus-4-8".into());
        },
    );
    let (state, providers) = played_host(cx, store);
    let provider = first_turn(&state, cx, &providers, id, 0);
    provider.play([
        AgentEvent::BackgroundTasksChanged { count: background },
        completed_turn("turn"),
    ]);
    cx.run_until_seen(|view| view.status(id).running_turn.is_none());
    state
        .command(
            cx,
            Command::SetActiveModel {
                session_id: id.into(),
                provider: ProviderKind::ClaudeCode,
                model: Some(chosen.into()),
                profile_id: None,
            },
        )
        .unwrap();
    (state, providers, provider)
}

fn children_hold(activity: &tcode_protocol::SessionActivity) -> bool {
    activity.background.agents > 0 || activity.unsettled > 0
}

fn stored_terminal_thread(store: &SessionStore) -> String {
    let cwd = store.root().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    let meta = SessionMeta::new(ProviderKind::Codex, cwd, None);
    store.upsert_meta(&meta).unwrap();
    meta.id
}

fn session_status_topic(session_id: &str) -> Subscription {
    Subscription::new(Topic::SessionStatus {
        session_id: session_id.to_owned(),
    })
}

fn load_conversation(
    state: &TestEntity,
    cx: &mut TestAppContext,
    id: u64,
    session_id: &str,
) -> SessionStatus {
    state.deliver(
        cx,
        id,
        tcode_protocol::ClientPayload::Subscribe(session_status_topic(session_id)),
    );
    cx.run_until_sent(|message| match message {
        HostMessage::Event(EventEnvelope {
            request_id: Some(reply),
            event: ServerEvent::SessionStatusReplaced(status),
            ..
        }) if *reply == id => Some(status.as_ref().clone()),
        _ => None,
    })
    .0
}

fn leave_conversation(state: &TestEntity, cx: &mut TestAppContext, id: u64, session_id: &str) {
    state.deliver(
        cx,
        id,
        tcode_protocol::ClientPayload::Unsubscribe(session_status_topic(session_id)),
    );
    cx.run_until_parked();
}

fn open_terminal_drawer(state: &TestEntity, cx: &mut TestAppContext, id: u64, session_id: &str) {
    state.dispatch_command(
        cx,
        id,
        Command::ToggleTerminalPanel {
            session_id: session_id.to_owned(),
        },
    );
    cx.run_until(|state| {
        state
            .resident(session_id)
            .is_some_and(|thread| !thread.terminal_workspace.terminals.is_empty())
    });
}

fn assert_drawer_closed_without_terminals(state: &TestEntity, status: &SessionStatus) {
    assert!(!status.terminal_open, "the drawer is open");
    assert_eq!(status.terminal_height, 240.);
    assert!(status.terminals.is_empty());
    state.read(|state| {
        assert!(
            !state
                .pending_terminal_spawns
                .contains_key(&status.session_id),
            "a terminal is starting that nobody asked for"
        );
    });
}

fn persisted_assistant_event(text: &str) -> AgentEvent {
    ev::assistant(&format!("item-{text}"), text)
}

fn init_git_repo(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    run_git(root, &["init", "-b", "main"]).unwrap();
    let config = root.join(".git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(
        "[commit]\n\tgpgsign = false\n\
         [core]\n\thooksPath = .no-hooks\n\tautocrlf = false\n\
         [user]\n\tname = tcode\n\temail = tcode@localhost\n",
    );
    std::fs::write(&config, text).unwrap();
    std::fs::write(root.join("tracked.txt"), "initial\n").unwrap();
    run_git(root, &["add", "tracked.txt"]).unwrap();
    run_git(root, &["commit", "-m", "initial"]).unwrap();
}

fn streamed_turn_events(turns: u64) -> Vec<(u64, AgentEvent)> {
    (0..turns)
        .flat_map(|turn| {
            let mut events = vec![
                ev::user(&format!("user-{turn}"), &format!("question {turn}")),
                ev::turn_started(&format!("turn-{turn}")),
            ];
            events.extend(
                (0..300).map(|_| {
                    ev::delta("pi-assistant-0:0", agent::DeltaKind::AssistantText, "word ")
                }),
            );
            events.push(ev::turn_done(&format!("turn-{turn}")));
            events
                .into_iter()
                .enumerate()
                .map(move |(offset, event)| (turn * 1000 + offset as u64, event))
        })
        .collect()
}

fn persist_streamed_turns(store: &SessionStore, id: &str, turns: u64) -> Vec<StoredEvent> {
    let appends: Vec<_> = streamed_turn_events(turns)
        .into_iter()
        .map(|(ts, event)| tcode_services::store::Mutation::append_event(id, ts, &event).unwrap())
        .collect();
    store.apply(&appends).unwrap();
    store.read_events(id).unwrap()
}

fn tool_call(id: &str, output: String) -> StoredEvent {
    stored(
        1,
        ev::completed(item::tool(
            id,
            "screenshot",
            serde_json::json!({}),
            Some(&output),
            ItemStatus::Completed,
        )),
    )
}

fn stored_snapshot(ts: u64, turn: &str, diff: &str) -> String {
    format!(
        "{{\"ts\":{ts},\"event\":{{\"type\":\"turn_changes_updated\",\"turn_id\":\"{turn}\",\
         \"changes\":[{{\"path\":\"f\",\"kind\":\"modify\",\"diff\":{}}}],\
         \"completeness\":\"exact\"}}}}\n",
        serde_json::to_string(&Some(diff).filter(|diff| !diff.is_empty())).unwrap()
    )
}

fn session_log(records: impl IntoIterator<Item = StoredEvent>) -> SessionLog {
    let records: Vec<_> = records.into_iter().collect();
    let rows = (0..records.len() as u64).collect();
    SessionLog::new(tcode_services::store::EventLog {
        next_row: records.len() as u64,
        records,
        rows,
    })
}

fn events_reply(state: &AppState, subscription: &Subscription) -> EventEnvelope {
    let Topic::SessionEvents { session_id } = &subscription.topic else {
        panic!("a subscription to a session's events")
    };
    EventEnvelope {
        request_id: None,
        topic: subscription.topic.clone(),
        event: state.event_records[session_id].events_window(subscription, None),
    }
}

fn send_to_host(
    state: &TestEntity,
    cx: &mut TestAppContext,
    id: u64,
    payload: tcode_protocol::ClientPayload,
) {
    state.deliver(cx, id, payload);
}

fn answered(cx: &mut TestAppContext, id: u64) -> Vec<HostMessage> {
    cx.run_until_sent(|message| {
        matches!(message, HostMessage::Ack { id: reply, .. } | HostMessage::QueryResult { id: reply, .. } if *reply == id)
            .then_some(())
    })
    .1
}

fn through_pipe(
    state: &TestEntity,
    cx: &mut TestAppContext,
    id: u64,
    payload: tcode_protocol::ClientPayload,
) -> Vec<HostMessage> {
    send_to_host(state, cx, id, payload);
    answered(cx, id)
}

fn subscribe_events(session_id: &str, after: Option<u64>) -> tcode_protocol::ClientPayload {
    tcode_protocol::ClientPayload::Subscribe(Subscription {
        known_index: None,
        topic: Topic::SessionEvents {
            session_id: session_id.into(),
        },
        after,
    })
}

fn unsubscribe_events(session_id: &str) -> tcode_protocol::ClientPayload {
    tcode_protocol::ClientPayload::Unsubscribe(Subscription::new(Topic::SessionEvents {
        session_id: session_id.into(),
    }))
}

fn history_page(session_id: &str, before: u64) -> tcode_protocol::ClientPayload {
    tcode_protocol::ClientPayload::Query(tcode_protocol::Query::SessionHistoryPage {
        session_id: session_id.into(),
        before,
        limit: 200,
    })
}

#[derive(Debug, Clone, PartialEq)]
struct Window {
    from: u64,
    end: u64,
    records: Vec<StoredEvent>,
    total: u64,
    total_turns: u64,
}

fn window_of(event: &ServerEvent) -> Option<Window> {
    match event {
        ServerEvent::SessionSnapshot {
            from,
            end,
            records,
            total,
            total_turns,
            ..
        } => Some(Window {
            from: *from,
            end: *end,
            records: records.clone(),
            total: *total,
            total_turns: *total_turns,
        }),
        _ => None,
    }
}

fn window_reply(messages: &[HostMessage], id: u64) -> Window {
    messages
        .iter()
        .find_map(|message| match message {
            HostMessage::Event(EventEnvelope {
                request_id: Some(request),
                event,
                ..
            }) if *request == id => window_of(event),
            _ => None,
        })
        .expect("a window answers the subscription")
}

fn query_reply(messages: &[HostMessage], id: u64) -> QueryResponse {
    messages
        .iter()
        .find_map(|message| match message {
            HostMessage::QueryResult { id: reply, result } if *reply == id => {
                Some(result.clone().expect("query succeeds"))
            }
            _ => None,
        })
        .expect("the query is answered")
}

fn open_stored_session(store: &SessionStore, id: &str) -> SessionMeta {
    let mut meta = SessionMeta::new(ProviderKind::ClaudeCode, store.root().clone(), None);
    meta.id = id.into();
    store.upsert_meta(&meta).unwrap();
    meta
}

fn next_host_event(events: &async_channel::Receiver<EventEnvelope>) -> EventEnvelope {
    events
        .recv_blocking()
        .expect("the host publishes the lifecycle change before it stops")
}

fn a_message_after_its_process_went_mid_turn_runs_a_turn_of_its_own(restarted: bool) {
    let test_store = TestStore::new("tcode-gone-mid-turn-test");
    let cwd = test_store.root().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    let mut meta = SessionMeta::new(ProviderKind::ClaudeCode, cwd, None);
    meta.id = "thread".into();
    let work = [
        AgentEvent::TurnStarted {
            turn_id: "turn-1".into(),
        },
        AgentEvent::ItemStarted(ThreadItem {
            id: "build".into(),
            parent_item_id: None,
            content: ItemContent::CommandExecution {
                command: "make".into(),
                input: Vec::new(),
                output: String::new(),
                exit_code: None,
                status: ItemStatus::InProgress,
            },
        }),
    ];
    let stopped = test_clock().host_clock().unix_millis();
    test_store.upsert_meta(&meta).unwrap();
    if restarted {
        let cx = &mut TestAppContext::default();
        let (state, providers) = played_host(cx, &test_store);
        state.open(cx, "thread");
        state.send(cx, "thread", "Do the task");
        let provider = providers.started(cx, 0);
        provider.start_turn(cx, "turn-1");
        provider.play([work[1].clone()]);
        provider.fence(cx, "thread");
        assert_eq!(cx.now_millis(), stopped);
    }
    let scripted = scripted_provider(ProviderKind::ClaudeCode);
    let commands = scripted.commands.clone();
    let mut cx = TestAppContext::default();
    cx.clock.advance(Duration::from_secs(3_600));
    let state = cx.new_entity({
        let mut state = TestClientState::new((*test_store).clone());
        state.set_provider_launcher(scripted.launcher);
        state
    });
    state.update(&mut cx, |state, cx| state.select_session("thread", cx));
    cx.run_until(|state| {
        !restarted
            || state
                .resident("thread")
                .is_some_and(|session| !session.timeline.turns.is_empty())
    });
    let send = |cx: &mut TestAppContext, id, text: &str, turn: usize| {
        state.dispatch_command(
            cx,
            id,
            Command::SendTurn {
                session_id: "thread".into(),
                text: text.into(),
                attachment_paths: Vec::new(),
            },
        );
        let SessionCommand::SendTurn { delivery_id, .. } = cx.run_until_command(&commands) else {
            panic!("expected the message to reach the provider")
        };
        for event in [
            AgentEvent::TurnAccepted { delivery_id },
            AgentEvent::TurnStarted {
                turn_id: "turn-1".into(),
            },
        ] {
            scripted.events.try_send(event).unwrap();
        }
        cx.run_until(|state| {
            state.resident("thread").is_some_and(|session| {
                session.timeline.turns.get(turn).is_some_and(|turn| {
                    turn.running && turn.provider_turn_id.as_deref() == Some("turn-1")
                })
            })
        });
    };
    if !restarted {
        send(&mut cx, 1, "Do the task", 0);
        for event in [
            work[1].clone(),
            AgentEvent::SessionClosed {
                reason: Some("claude exited with exit status: 1".into()),
            },
        ] {
            scripted.events.try_send(event).unwrap();
        }
        cx.run_until(|state| {
            state
                .resident("thread")
                .is_some_and(|session| matches!(session.runtime, Runtime::Idle))
        });
    }
    send(&mut cx, 2, "continue", 1);

    let turns = |state: &TestEntity| {
        let log = Timeline::fold_stored(&test_store.read_events("thread").unwrap());
        let opening = |index| {
            log.entries
                .iter()
                .find(|entry| entry.turn == index)
                .map(|entry| entry.content.clone())
        };
        let statuses = log.turns.iter().map(|turn| turn.status).collect::<Vec<_>>();
        let running = state.read(|state| {
            state
                .session_status_snapshot("thread")
                .unwrap()
                .running_turn
                .map(|turn| turn.turn)
        });
        (statuses, opening(1), running)
    };
    let continued = Some(EntryContent::Item(ItemContent::UserMessage {
        text: "continue".into(),
        attachments: Vec::new(),
    }));
    let running = (
        vec![Some(TurnStatus::Interrupted), None],
        continued.clone(),
        Some(1),
    );
    assert_eq!(turns(&state), running);
    if restarted {
        let abandoned =
            Timeline::fold_stored(&test_store.read_events("thread").unwrap()).turns[0].end_ts;
        assert_eq!(
            abandoned,
            Some(stopped),
            "the abandoned turn ends when its work stopped, not when it was reopened"
        );
    }
    state.update(&mut cx, |state, cx| state.park_active(cx));
    state.reopen(&mut cx, "thread");
    assert_eq!(turns(&state), running, "coming back ended the turn");

    scripted
        .events
        .try_send(AgentEvent::TurnCompleted {
            turn_id: "turn-1".into(),
            status: TurnStatus::Completed,
            usage: None,
        })
        .unwrap();
    cx.run_until(|state| {
        state
            .resident("thread")
            .is_some_and(|session| !session.turn_in_flight)
    });
    assert_eq!(
        turns(&state),
        (
            vec![Some(TurnStatus::Interrupted), Some(TurnStatus::Completed)],
            continued,
            None,
        )
    );
}

fn write_files(base: &Path, files: &[(&str, &str)]) {
    for (rel, body) in files {
        let p = base.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
}

fn connect_mux_link(mux: &tcode_traverse::HostMux) -> tcode_client::HostLink {
    let conn = mux.attach(
        tcode_protocol::Principal::Full,
        tcode_client::attachment::AttachmentPolicy::network(),
    );
    let link = tcode_client::HostLink::new(conn.to_host, conn.from_host);
    smol::spawn({
        let link = link.clone();
        async move { link.pump().await }
    })
    .detach();
    link
}

fn seed_family(
    store: &SessionStore,
    members: &[(&str, Option<&str>)],
    ts: u64,
    events: &[AgentEvent],
) {
    for (id, parent) in members {
        stored_thread(store, id, ProviderKind::Codex, store.root(), |m| {
            m.parent_session_id = parent.map(str::to_owned);
        });
        for event in events {
            store.append_event(id, ts, event).unwrap();
        }
    }
}

struct IndexHost {
    host: crate::pipe::SpawnedHost,
    link: tcode_client::HostLink,
    events: async_channel::Receiver<EventEnvelope>,
}

impl IndexHost {
    fn spawn(store: SessionStore, clock: Option<crate::clock::HostClock>) -> Self {
        let mut services = crate::pipe::HostServices::default();
        if let Some(c) = clock {
            services.clock = c;
        }
        let host = crate::pipe::spawn_host(store, services).unwrap();
        let link = host.link();
        let events = crate::pipe::p4b_tests::observed_events(&link);
        link.subscribe(Subscription::new(Topic::Index)).unwrap();
        Self { host, link, events }
    }

    fn next_snapshot(&self) -> tcode_protocol::IndexSnapshot {
        loop {
            if let ServerEvent::IndexSnapshot(snapshot) = next_host_event(&self.events).event {
                return snapshot;
            }
        }
    }

    fn wait_settled(&self, id: &str, settled_at: u64) {
        loop {
            if let ServerEvent::IndexUpsertSession(meta) = next_host_event(&self.events).event
                && meta.id == id
                && meta.is_settled()
            {
                assert_eq!(meta.settled_at, Some(settled_at));
                break;
            }
        }
    }

    fn settled_threads(&self) -> tcode_protocol::SessionPage {
        match smol::block_on(self.link.query(tcode_protocol::Query::SettledSessions {
            scope: Default::default(),
            before: None,
            limit: u32::MAX,
        })) {
            Ok(QueryResponse::SettledSessions(page)) => page,
            other => panic!("the settled threads could not be read: {other:?}"),
        }
    }

    fn shutdown(self) {
        self.link.shutdown_blocking().unwrap();
        self.host.to_host.close();
        self.host.stopped.recv_blocking().unwrap();
    }
}

mod acp_catalog;
mod background;
mod drafts;
mod handoff;
mod history;
mod mirrors;
mod orchestration;
mod providers;
mod queue;
mod settings;
mod settlement;
mod terminals;
mod threads;
mod turns;
mod worktrees;

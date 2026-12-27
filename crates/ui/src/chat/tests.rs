use super::ChatView;
use crate::store::WorkspaceStore;
use crate::test_client::{LiveHost, ScriptedHost};
use crate::test_frames::{draw, draw_settled};
use crate::window_state::WindowState;
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use std::sync::{Arc, atomic::AtomicU64};
use tcode_core::session::{EntryContent, StoredEvent, Timeline, TimelineEntry, TurnMeta};
use tcode_protocol::{Command, Query, QueryResponse, ServerEvent, SessionStatus, Topic};

pub(in crate::chat) use crate::chat::model::tests::{
    assistant, command, entry, reasoning, user_item,
};

pub(in crate::chat) static NEXT_RESIDENCY_TEST_ID: AtomicU64 = AtomicU64::new(0);

#[gpui::test]
fn a_compact_composer_shows_effort_approval_and_context(cx: &mut TestAppContext) {
    use gpui::px;
    let mut timeline = synthetic_markdown_timeline(1);
    timeline.usage = Some(agent::TokenUsage {
        used_tokens: Some(100_000),
        context_window: Some(200_000),
        ..Default::default()
    });
    let mut meta = thread_meta(None);
    meta.provider = agent::ProviderKind::Codex;
    meta.model = Some("effort-layout".into());
    let session_id = meta.id.clone();
    cx.update(crate::markdown::init);
    let mut host = LiveHost::bare(cx, "chat-residency-test", |disk, _| {
        disk.save_models(
            agent::ProviderKind::Codex,
            &[agent::ModelSpec {
                id: "effort-layout".into(),
                display_name: "A model with a long display name".into(),
                is_default: true,
                options: vec![agent::OptionDescriptor::Select {
                    id: "reasoningEffort".into(),
                    label: "Reasoning effort".into(),
                    options: vec![agent::SelectOption {
                        value: "xhigh".into(),
                        label: "Extra High".into(),
                        description: None,
                        unavailable: None,
                        speed: None,
                        summary: None,
                        approval: None,
                        apply: None,
                    }],
                    default_value: Some("xhigh".into()),
                    role: agent::OptionRole::Effort,
                    apply: Default::default(),
                    recommended: None,
                    permissive: None,
                    minimum: None,
                }],
                hears: false,
            }],
        )
        .unwrap();
        record_thread(disk, &meta, log_of(&timeline));
    });
    let store = host.store.clone();
    host.wait_until(cx, "model catalog", |cx| {
        store.read_with(cx, |store, _| {
            store
                .provider_model_catalog(agent::ProviderKind::Codex)
                .iter()
                .any(|model| model.id == "effort-layout")
        })
    });
    store.update(cx, |store, cx| store.show_alone(session_id.clone(), cx));
    host.wait_until(cx, "selected conversation", |cx| {
        store.read_with(cx, |store, cx| {
            !store.chat_loading_for(store.sole_thread().as_deref(), cx)
        })
    });
    let window_state = cx.new(|_| WindowState::default().with_compact(true));
    let (_view, cx) = crate::chat::tests::add_chat_window(cx, |window, cx| {
        ChatView::new(
            store.clone(),
            window_state,
            Some(session_id.clone()),
            window,
            cx,
        )
    });
    cx.simulate_resize(gpui::size(px(393.), px(852.)));
    draw_settled(cx);
    for (selector, what) in [
        ("permission-chip", "approval option"),
        ("traits-chip", "standalone effort option"),
        ("context-meter", "compact context meter"),
        ("composer-settings-drawer", "attached settings drawer"),
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{what}");
    }
    host.shutdown(cx);
}

pub(crate) fn add_chat_window(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut gpui::Window, &mut gpui::Context<ChatView>) -> ChatView,
) -> (Entity<ChatView>, &mut gpui::VisualTestContext) {
    struct Framed {
        chat: Entity<ChatView>,
        frame: Entity<super::ChatFrame>,
    }
    impl gpui::Render for Framed {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            self.frame.clone()
        }
    }
    let (root, cx) = cx.add_window_view(|window, cx| {
        let chat = cx.new(|cx| build(window, cx));
        let frame = chat.read(cx).frame();
        Framed { chat, frame }
    });
    let chat = root.read_with(cx, |root, _| root.chat.clone());
    (chat, cx)
}

pub(crate) fn add_chat_window_hosting_dialogs(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut gpui::Window, &mut gpui::Context<ChatView>) -> ChatView,
) -> (Entity<ChatView>, &mut gpui::VisualTestContext) {
    let mut chat = None;
    let (_root, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| build(window, cx));
        let frame = view.read(cx).frame();
        chat = Some(view);
        gpui_base::Root::new(frame, window, cx)
    });
    (chat.expect("the chat is built"), cx)
}

pub(crate) fn command_with_output(id: &str) -> Arc<TimelineEntry> {
    entry(
        id,
        EntryContent::Item(
            agent::test_support::item::cmd_done(
                id,
                &format!("run {id}"),
                &format!("output of {id}\n"),
                Some(0),
            )
            .content,
        ),
    )
}

pub(in crate::chat) fn command_open(
    cx: &mut gpui::VisualTestContext,
    id: &str,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    cx.debug_bounds(format!("command-output-{id}").leak())
}

pub(in crate::chat) fn at_turn(mut entry: Arc<TimelineEntry>, turn: usize) -> Arc<TimelineEntry> {
    Arc::make_mut(&mut entry).turn = turn;
    entry
}

pub(in crate::chat) fn synthetic_markdown_timeline(turn_count: usize) -> Timeline {
    let mut timeline = Timeline::default();
    timeline.turns = vec![TurnMeta::default(); turn_count];
    for turn in 0..turn_count {
        timeline.entries.extend([
            at_turn(
                entry(&format!("user-{turn}"), user_item(&format!("User {turn}"))),
                turn,
            ),
            at_turn(
                entry(
                    &format!("reasoning-{turn}"),
                    reasoning(&format!("Reasoning {turn}")),
                ),
                turn,
            ),
            at_turn(
                entry(
                    &format!("assistant-{turn}"),
                    assistant(&format!("Assistant {turn}")),
                ),
                turn,
            ),
        ]);
    }
    timeline
}

pub(in crate::chat) fn single_assistant_timeline(id: &str, text: &str) -> Timeline {
    let mut timeline = Timeline::default();
    timeline.turns = vec![TurnMeta::default()];
    timeline.entries.push(entry(id, assistant(text)));
    timeline
}

pub(in crate::chat) fn seed_chat(
    cx: &mut TestAppContext,
    timeline: Timeline,
) -> (Entity<WorkspaceStore>, Entity<WindowState>, String) {
    let (store, window_state, session_id, live, _) =
        seed_chat_scripted(cx, log_of(&timeline), false, None, false);
    cx.on_quit(move || drop(live));
    (store, window_state, session_id)
}

pub(in crate::chat) fn log_of(timeline: &Timeline) -> Vec<agent::AgentEvent> {
    use agent::AgentEvent;
    let turns = timeline
        .entries
        .iter()
        .map(|entry| entry.turn + 1)
        .max()
        .unwrap_or(0)
        .max(timeline.turns.len());
    let mut log = Vec::new();
    for turn in 0..turns {
        let turn_id = format!("turn-{turn}");
        log.push(AgentEvent::TurnStarted {
            turn_id: turn_id.clone(),
        });
        if let Some(checkpoint_id) = timeline
            .turns
            .get(turn)
            .and_then(|meta| meta.provider_checkpoint_id.clone())
        {
            log.push(AgentEvent::TurnCheckpoint {
                turn_id: turn_id.clone(),
                checkpoint_id,
            });
        }
        for entry in timeline.entries.iter().filter(|entry| entry.turn == turn) {
            match &entry.content {
                EntryContent::Item(content) => {
                    let running = serde_json::to_value(content)
                        .ok()
                        .and_then(|content| content.get("status").cloned())
                        .is_some_and(|status| status == "in_progress");
                    let item = agent::ThreadItem {
                        id: entry.id.clone(),
                        parent_item_id: None,
                        content: content.clone(),
                    };
                    log.push(if running {
                        AgentEvent::ItemStarted(item)
                    } else {
                        AgentEvent::ItemCompleted(item)
                    });
                }
                EntryContent::Steer {
                    text,
                    status,
                    attachments,
                } => {
                    log.push(AgentEvent::SteerRequested {
                        request_id: entry.id.clone(),
                        text: text.clone(),
                        attachments: attachments.clone(),
                    });
                    if *status == tcode_core::session::SteeringStatus::Accepted {
                        log.push(AgentEvent::SteerAccepted {
                            request_id: entry.id.clone(),
                        });
                    }
                }
                other => panic!("no event in this fixture records {other:?}"),
            }
        }
        if !timeline.turns.get(turn).is_some_and(|meta| meta.running) {
            log.push(AgentEvent::TurnCompleted {
                turn_id,
                status: agent::TurnStatus::Completed,
                usage: None,
            });
        }
    }
    if timeline.goal.is_some() {
        log.push(AgentEvent::GoalUpdated {
            goal: timeline.goal.clone(),
        });
    }
    if !timeline.plan_steps.is_empty() {
        log.push(AgentEvent::PlanUpdated {
            turn_id: None,
            explanation: timeline.plan_explanation.clone(),
            steps: timeline.plan_steps.clone(),
        });
    }
    if let Some(usage) = timeline.usage {
        log.push(AgentEvent::TokenUsage(usage));
    }
    log
}

pub(crate) fn thread_meta(
    provider: Option<agent::ProviderKind>,
) -> tcode_core::project::SessionMeta {
    let mut meta = tcode_core::project::SessionMeta::new(
        provider.unwrap_or(agent::ProviderKind::ClaudeCode),
        std::env::temp_dir(),
        None,
    );
    if provider.is_some() {
        meta.resume_cursor = Some(agent::ResumeCursor(
            serde_json::json!({"session_id": "seeded"}),
        ));
    }
    meta
}

pub(crate) fn record_thread(
    store: &tcode_services::store::SessionStore,
    meta: &tcode_core::project::SessionMeta,
    log: impl IntoIterator<Item = agent::AgentEvent>,
) {
    use tcode_services::store::Mutation;
    let mut mutations = vec![Mutation::upsert_meta(meta.clone())];
    for (ts, event) in log.into_iter().enumerate() {
        mutations.push(Mutation::append_event(&meta.id, ts as u64, &event).unwrap());
    }
    store
        .apply(&mutations)
        .expect("record the thread and its log");
}

pub(crate) struct RunningThread {
    pub(crate) store: Entity<WorkspaceStore>,
    pub(crate) session_id: String,
    pub(crate) provider: ScriptedHandles,
}

pub(in crate::chat) fn live_turn(cx: &mut TestAppContext) -> (LiveHost, String, ScriptedHandles) {
    let meta = thread_meta(None);
    let scripts = tcode_runtime::app::Scripts::default();
    cx.update(crate::markdown::init);
    let mut live = LiveHost::with_services(
        cx,
        "chat-residency-test",
        tcode_runtime::pipe::HostServices {
            provider_launcher: scripts.launcher(),
            ..Default::default()
        },
        |disk, _| record_thread(disk, &meta, []),
    );
    show_thread(&live.store.clone(), &mut live.driver, &meta.id, cx);
    let provider = scripted_turn(
        &scripts,
        &mut live.driver,
        &meta.id,
        agent::ProviderKind::ClaudeCode,
        cx,
    );
    (live, meta.id, provider)
}

pub(in crate::chat) fn show_thread(
    store: &Entity<WorkspaceStore>,
    driver: &mut crate::store::tests::LocalHostDriver,
    thread: &str,
    cx: &mut TestAppContext,
) {
    store.update(cx, |store, cx| store.show_alone(thread.to_owned(), cx));
    driver.wait_until(cx, "selected conversation", |cx| {
        store.read_with(cx, |store, cx| !store.chat_loading_for(Some(thread), cx))
    });
}

pub(in crate::chat) fn open_shown<'a>(
    store: &Entity<WorkspaceStore>,
    thread: &str,
    size: gpui::Size<gpui::Pixels>,
    cx: &'a mut TestAppContext,
) -> (Entity<ChatView>, &'a mut VisualTestContext) {
    let store = store.clone();
    cx.update(|cx| cx.set_reduce_motion(true));
    let window_state = cx.new(|_| WindowState::default());
    let (chat, cx) = add_chat_window(cx, |window, cx| {
        ChatView::new(store, window_state, Some(thread.to_owned()), window, cx)
    });
    cx.simulate_resize(size);
    (chat, cx)
}

pub(crate) fn running_thread(
    cx: &mut TestAppContext,
    events: Vec<agent::AgentEvent>,
    arrived: impl Fn(&WorkspaceStore, &gpui::App) -> bool,
) -> RunningThread {
    let (mut live, session_id, provider) = live_turn(cx);
    let store = live.store.clone();
    for event in events {
        provider.1.try_send(event).unwrap();
    }
    live.wait_until(cx, "the provider's events", |cx| {
        store.read_with(cx, |store, cx| {
            arrived(store, cx)
                && store
                    .sole_status(cx)
                    .is_some_and(|status| status.activity.turn_running)
        })
    });
    cx.on_quit(move || drop(live));
    RunningThread {
        store,
        session_id,
        provider,
    }
}

pub(crate) fn scripted_turn(
    scripts: &tcode_runtime::app::Scripts,
    driver: &mut crate::store::tests::LocalHostDriver,
    thread: &str,
    provider: agent::ProviderKind,
    cx: &mut TestAppContext,
) -> ScriptedHandles {
    let scripted = scripts.script(provider);
    let handles = (scripted.commands.clone(), scripted.events.clone());
    driver.command(
        cx,
        tcode_protocol::Command::SendTurn {
            session_id: thread.to_string(),
            text: "Go on.".into(),
            attachment_paths: Vec::new(),
        },
    );
    loop {
        if let agent::SessionCommand::SendTurn { delivery_id, .. } = driver.recv(cx, &handles.0) {
            handles
                .1
                .try_send(agent::AgentEvent::TurnAccepted { delivery_id })
                .unwrap();
            return handles;
        }
    }
}

pub(crate) fn seeded_store(
    cx: &mut TestAppContext,
    log: impl IntoIterator<Item = agent::AgentEvent>,
    paged: bool,
    provider: Option<agent::ProviderKind>,
    launcher: tcode_runtime::app::ProviderLauncher,
) -> (LiveHost, String) {
    let meta = thread_meta(provider);
    let warnings = (0..if paged { 2000 } else { 0 }).map(|_| agent::AgentEvent::Warning {
        message: "short".into(),
    });
    let log: Vec<_> = warnings.chain(log).collect();
    cx.update(crate::markdown::init);
    let live = LiveHost::with_services(
        cx,
        "chat-residency-test",
        tcode_runtime::pipe::HostServices {
            provider_launcher: launcher,
            ..Default::default()
        },
        |disk, _| record_thread(disk, &meta, log),
    );
    (live, meta.id)
}

pub(in crate::chat) fn seeded_chat_host_on(
    cx: &mut TestAppContext,
    log: Vec<agent::AgentEvent>,
    paged: bool,
    provider: Option<agent::ProviderKind>,
    launcher: tcode_runtime::app::ProviderLauncher,
) -> (tcode_runtime::pipe::SpawnedHost, String) {
    cx.update(crate::test_client::init);
    cx.update(crate::markdown::init);
    let store = tcode_services::store::SessionStore::open_at(crate::store::tests::scratch_root(
        "chat-residency-test",
    ))
    .expect("test session store");
    let meta = thread_meta(provider);
    let warnings = (0..if paged { 2000 } else { 0 }).map(|_| agent::AgentEvent::Warning {
        message: "short".into(),
    });
    record_thread(&store, &meta, warnings.chain(log));
    let host = tcode_runtime::pipe::spawn_host(
        store,
        tcode_runtime::pipe::HostServices {
            provider_launcher: launcher,
            ..Default::default()
        },
    )
    .expect("spawn test host");
    (host, meta.id)
}

pub(in crate::chat) struct TwoThreads {
    pub(in crate::chat) store: Entity<WorkspaceStore>,
    pub(in crate::chat) live: LiveHost,
    pub(in crate::chat) scripts: tcode_runtime::app::Scripts,
    pub(in crate::chat) first: String,
    pub(in crate::chat) second: String,
}

pub(in crate::chat) fn seed_two_threads(
    cx: &mut TestAppContext,
    first: Timeline,
    second: Timeline,
) -> TwoThreads {
    let (first_meta, second_meta) = (thread_meta(None), thread_meta(None));
    let scripts = tcode_runtime::app::Scripts::default();
    cx.update(crate::markdown::init);
    let mut live = LiveHost::with_services(
        cx,
        "chat-residency-test",
        tcode_runtime::pipe::HostServices {
            provider_launcher: scripts.launcher(),
            ..Default::default()
        },
        |disk, _| {
            record_thread(disk, &first_meta, log_of(&first));
            record_thread(disk, &second_meta, log_of(&second));
        },
    );
    let store = live.store.clone();
    store.update(cx, |store, cx| store.show_alone(first_meta.id.clone(), cx));
    live.wait_until(cx, "chat baseline", |cx| {
        store.read_with(cx, |store, cx| {
            !store.chat_loading_for(store.sole_thread().as_deref(), cx)
        })
    });
    TwoThreads {
        store,
        live,
        scripts,
        first: first_meta.id,
        second: second_meta.id,
    }
}

impl TwoThreads {
    pub(in crate::chat) fn bind(
        &mut self,
        chat: &Entity<ChatView>,
        thread: &str,
        cx: &mut gpui::VisualTestContext,
    ) {
        let store = self.store.clone();
        store.update(cx, |store, cx| store.show_alone(thread.to_string(), cx));
        chat.update(cx, |chat, cx| {
            chat.set_session(Some(thread.to_string()), cx)
        });
        self.live
            .wait_until(cx, "the bound thread's history", |cx| {
                store.read_with(cx, |store, cx| {
                    !store.chat_loading_for(store.sole_thread().as_deref(), cx)
                })
            });
    }

    pub(in crate::chat) fn shutdown(self, cx: &mut gpui::VisualTestContext) {
        self.live.shutdown(cx);
    }
}

pub(crate) type ScriptedHandles = (
    smol::channel::Receiver<agent::SessionCommand>,
    smol::channel::Sender<agent::AgentEvent>,
);

pub(in crate::chat) fn seed_chat_scripted(
    cx: &mut TestAppContext,
    log: Vec<agent::AgentEvent>,
    paged: bool,
    provider: Option<agent::ProviderKind>,
    script: bool,
) -> (
    Entity<WorkspaceStore>,
    Entity<WindowState>,
    String,
    LiveHost,
    Option<ScriptedHandles>,
) {
    let scripted = provider
        .filter(|_| script)
        .map(tcode_runtime::app::scripted_provider);
    let launcher = scripted
        .as_ref()
        .map(|scripted| scripted.launcher.clone())
        .unwrap_or_default();
    let (mut live, session_id) = seeded_store(cx, log, paged, provider, launcher);
    let scripted = scripted.map(|scripted| (scripted.commands.clone(), scripted.events.clone()));
    let store = live.store.clone();
    if paged {
        let link = live.driver.link.clone();
        live.driver
            .await_with_events(
                cx,
                link.query(tcode_protocol::Query::SessionHistoryPage {
                    session_id: session_id.clone(),
                    before: u64::MAX,
                    limit: 1,
                }),
            )
            .expect("the seeded history is read");
    }
    store.update(cx, |store, cx| store.show_alone(session_id.clone(), cx));
    live.wait_until(cx, "selected conversation", |cx| {
        store.read_with(cx, |store, cx| {
            !store.chat_loading_for(store.sole_thread().as_deref(), cx)
                && store
                    .chat_git_controls_for(store.sole_thread().as_deref(), cx)
                    .is_some()
        })
    });
    let window_state = cx.new(|_| WindowState::default());
    (store, window_state, session_id, live, scripted)
}

pub(in crate::chat) struct ScriptedThread {
    pub(in crate::chat) host: ScriptedHost,
    pub(in crate::chat) store: Entity<WorkspaceStore>,
    pub(in crate::chat) records: Vec<StoredEvent>,
    pub(in crate::chat) held_from: usize,
    pub(in crate::chat) status: SessionStatus,
}

pub(in crate::chat) const THREAD: &str = "scripted";

pub(in crate::chat) fn events_topic() -> Topic {
    Topic::SessionEvents {
        session_id: THREAD.into(),
    }
}

pub(in crate::chat) use agent::test_support::ev::{assistant as answer_event, user as user_event};

pub(in crate::chat) fn qa_turns(count: usize, repeat: usize) -> Vec<agent::AgentEvent> {
    (0..count)
        .flat_map(|turn| {
            [
                agent::test_support::ev::turn_started(&turn.to_string()),
                user_event(&format!("user-{turn}"), &format!("Question {turn}")),
                answer_event(
                    &format!("answer-{turn}"),
                    &format!("Answer {turn}, one paragraph of several.\n\n").repeat(repeat),
                ),
                agent::test_support::ev::turn_done(&turn.to_string()),
            ]
        })
        .collect()
}

impl ScriptedThread {
    pub(in crate::chat) fn new(
        cx: &mut TestAppContext,
        events: Vec<agent::AgentEvent>,
        held_from: usize,
        running: bool,
    ) -> Self {
        let host = ScriptedHost::local(cx);
        cx.update(crate::markdown::init);
        let mut status = crate::store::tests::draft_status();
        status.session_id = THREAD.into();
        status.draft = false;
        let mut meta = tcode_core::project::SessionMeta::new(
            agent::ProviderKind::Codex,
            std::env::temp_dir(),
            None,
        );
        meta.id = THREAD.into();
        host.store
            .update(cx, |store, cx| store.show_alone(THREAD.into(), cx));
        let store = host.store.clone();
        let mut thread = Self {
            host,
            store,
            records: Vec::new(),
            held_from,
            status,
        };
        thread.host.seed_settings(Default::default());
        thread.host.seed_index(vec![], vec![meta]);
        thread.send_window(events);
        thread.set_running(running);
        thread
    }

    pub(in crate::chat) fn event(&self, topic: Topic, event: ServerEvent) {
        self.host.push(topic, event);
    }

    pub(in crate::chat) fn clear_outgoing(&self) {
        let _ = self.host.drain_outgoing();
    }

    pub(in crate::chat) fn commands(&self) -> Vec<Command> {
        self.host
            .commands()
            .into_iter()
            .map(|(_, cmd)| cmd)
            .collect()
    }

    pub(in crate::chat) fn turns(&self) -> u64 {
        self.records
            .iter()
            .filter(|record| matches!(record.event, agent::AgentEvent::TurnStarted { .. }))
            .count() as u64
    }

    pub(in crate::chat) fn set_running(&mut self, running: bool) {
        self.status.activity.turn_running = running;
        self.status.running_turn = running.then(|| tcode_core::session::RunningTurn {
            turn: self.turns() - 1,
            started_at: None,
        });
        self.host.seed_status(self.status.clone());
    }

    pub(in crate::chat) fn send_window(&mut self, events: Vec<agent::AgentEvent>) {
        self.records
            .extend(events.into_iter().map(StoredEvent::from));
        let end = self.records.len() as u64;
        let total_turns = self.turns();
        self.event(
            events_topic(),
            ServerEvent::SessionSnapshot {
                from: self.held_from as u64,
                end,
                records: self.records[self.held_from..].to_vec(),
                total: end,
                total_turns,
                truncated: false,
            },
        );
    }

    pub(in crate::chat) fn stream(&mut self, events: Vec<agent::AgentEvent>) {
        for event in events {
            let record = StoredEvent::from(event);
            self.records.push(record.clone());
            self.event(events_topic(), ServerEvent::SessionEvent(record));
        }
    }

    pub(in crate::chat) fn answer_page(&mut self, records: usize) -> Option<u64> {
        let asked: Vec<_> = self
            .host
            .queries()
            .into_iter()
            .filter_map(|(id, query)| match query {
                Query::SessionHistoryPage { before, .. } => Some((id, before)),
                Query::ThreadTurnMarks { .. } => {
                    let marks =
                        tcode_core::turn_marks::turn_marks(&Timeline::fold_stored(&self.records));
                    self.host
                        .reply_query(id, Ok(QueryResponse::ThreadTurnMarks(marks)));
                    None
                }
                _ => None,
            })
            .collect();
        assert!(asked.len() <= 1, "one page in flight: {asked:?}");
        let (id, before) = *asked.first()?;
        let from = (before as usize).saturating_sub(records);
        self.held_from = from;
        self.host.reply_query(
            id,
            Ok(QueryResponse::SessionHistoryPage {
                records: self.records[from..before as usize].to_vec(),
                from: from as u64,
                end: before,
                truncated: false,
            }),
        );
        Some(before)
    }

    pub(in crate::chat) fn settle_pages(&mut self, cx: &mut VisualTestContext) {
        let pages = std::iter::from_fn(|| {
            cx.run_until_parked();
            draw(cx);
            cx.update(|window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
            let before = self.answer_page(8)?;
            cx.run_until_parked();
            Some(before)
        })
        .take(100)
        .count();
        assert!(pages < 100, "the prefetch settles");
    }

    pub(in crate::chat) fn deliver(&self, cx: &mut VisualTestContext) {
        cx.run_until_parked();
    }

    pub(in crate::chat) fn open<'a>(
        &self,
        cx: &'a mut TestAppContext,
    ) -> (Entity<ChatView>, &'a mut VisualTestContext) {
        self.open_at(gpui::size(gpui::px(1_024.), gpui::px(700.)), cx)
    }

    pub(in crate::chat) fn open_at<'a>(
        &self,
        size: gpui::Size<gpui::Pixels>,
        cx: &'a mut TestAppContext,
    ) -> (Entity<ChatView>, &'a mut VisualTestContext) {
        let store = self.store.clone();
        let window_state = cx.new(|_| WindowState::default());
        let (view, cx) = crate::chat::tests::add_chat_window(cx, |window, cx| {
            ChatView::new(store, window_state, Some(THREAD.to_owned()), window, cx)
        });
        cx.simulate_resize(size);
        (view, cx)
    }
}

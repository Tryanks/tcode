use std::path::PathBuf;

use agent_client_protocol::v1::schema as acp;
use serde_json::{Map, Value, json};

use super::{Cursor, Questions};
use crate::acp_session::{Dialect as _, State};
use crate::{
    AgentEvent, ItemContent, ItemStatus, LaunchEnv, PlanStepStatus, SessionOptions, ThreadItem,
    TurnStatus, assert_ev,
};

const RECORDED: &str = include_str!("../../tests/fixtures/cursor/recorded_signed_out.jsonl");
const SOURCE: &str = include_str!("../../tests/fixtures/cursor/source_derived.json");
const SESSION: &str = "4f1b6a52-8e0c-4c1d-9a57-2d3b1e7c9a10";

fn source(name: &str) -> Value {
    let value = serde_json::from_str::<Value>(SOURCE).unwrap()[name].clone();
    assert!(!value.is_null(), "no source-derived fixture {name}");
    value
}

fn options() -> SessionOptions {
    SessionOptions::for_query(
        std::env::temp_dir(),
        Some(PathBuf::from("/opt/cursor/bin/cursor-agent")),
        LaunchEnv::default(),
        Default::default(),
    )
}

fn turn(
    cursor: &Cursor,
    state: &mut State,
    updates: impl IntoIterator<Item = (String, Value)>,
) -> Vec<AgentEvent> {
    let mut events = state.begin_agent_turn("turn-1");
    for (session, update) in updates {
        let params = json!({ "sessionId": session, "update": update });
        events.extend(
            match serde_json::from_value::<acp::SessionNotification>(params.clone()) {
                Ok(n) => cursor.session_update(state, n),
                Err(_) => cursor.notification(state, "session/update", params),
            },
        );
    }
    let end = cursor.turn_end(
        state,
        Ok(serde_json::from_str(r#"{"stopReason":"end_turn"}"#).unwrap()),
    );
    events.extend(state.end_turn("turn-1", end));
    events
}

fn own(updates: Value) -> impl Iterator<Item = (String, Value)> {
    updates
        .as_array()
        .unwrap()
        .clone()
        .into_iter()
        .map(|u| (SESSION.into(), u))
}

fn last_item<'a>(events: &'a [AgentEvent], id: &str) -> &'a ThreadItem {
    events
        .iter()
        .rev()
        .find_map(|e| match e {
            AgentEvent::ItemStarted(i)
            | AgentEvent::ItemUpdated(i)
            | AgentEvent::ItemCompleted(i)
                if i.id == id =>
            {
                Some(i)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no item {id} in {events:#?}"))
}

fn turn_status(events: &[AgentEvent]) -> TurnStatus {
    events
        .iter()
        .find_map(|e| match e {
            AgentEvent::TurnCompleted { status, usage, .. } => {
                assert_eq!(*usage, None, "Cursor reports no usage");
                Some(*status)
            }
            _ => None,
        })
        .unwrap()
}

#[test]
fn a_signed_out_start_says_how_to_sign_in() {
    let refused: Value = serde_json::from_str(RECORDED.lines().nth(2).unwrap()).unwrap();
    let error: agent_client_protocol::Error =
        serde_json::from_value(refused["error"].clone()).unwrap();
    let failure = super::start_failure(&error, "could not start a session");
    assert!(
        matches!(&failure, crate::AgentError::Provider(m) if m.contains("Cursor is not signed in") && m.contains("cursor-agent login"))
    );
}

#[test]
fn a_session_launches_cursor_s_acp_server() {
    let opts = options();
    let launch = Cursor::new(&opts).launch(&opts).unwrap();
    assert_eq!(
        launch.program,
        PathBuf::from("/opt/cursor/bin/cursor-agent")
    );
    assert_eq!(launch.args, ["--force", "acp"]);
    assert_eq!(
        launch.client_meta.map(Value::Object),
        Some(json!({ "parameterizedModelPicker": true, "subagents": true }))
    );
}

#[test]
fn catalog_ids_are_the_model_values_cursor_accepts() {
    let models = super::catalog(&source("list_available_models"));
    let ids: Vec<_> = models.iter().map(|m| (&*m.id, &*m.display_name)).collect();
    assert_eq!(ids, [("composer-1", "Composer 1"), ("gpt-5", "GPT-5")]);
}

#[test]
fn tool_results_are_judged_by_their_raw_output_and_cursors_failure_text_fails_the_turn() {
    let opts = options();
    let cursor = Cursor::new(&opts);
    let mut state = State::new(crate::ProviderKind::Cursor, opts.cwd.clone());
    let events = turn(&cursor, &mut state, own(source("turn_tools")));

    assert_ev!(&last_item(&events, "call_shell_1").content, ItemContent::CommandExecution { command, output, exit_code: Some(101), status: ItemStatus::Failed, .. } if command == "cargo build" && output == "error[E0425]: cannot find value `x`");
    assert_ev!(&last_item(&events, "call_edit_1").content, ItemContent::FileChange { changes, status: ItemStatus::Completed, .. } if changes[0].path == "src/lib.rs");
    assert_ev!(&last_item(&events, "call_mcp_1").content, ItemContent::ToolCall { name, input, status: ItemStatus::Declined, .. } if name == "github/create_issue" && *input == json!({"title": "Build broke"}));
    assert_ev!(
        &last_item(&events, "call_grep_1").content,
        ItemContent::ToolCall {
            status: ItemStatus::Completed,
            ..
        }
    );
    assert_eq!(turn_status(&events), TurnStatus::Completed);

    let events = turn(
        &cursor,
        &mut state,
        own(json!([
            { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Retrying." } },
            source("run_error"),
        ])),
    );
    assert_eq!(turn_status(&events), TurnStatus::Failed);
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ItemCompleted(ThreadItem {
                content: ItemContent::AssistantMessage { text, .. },
                ..
            }) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        text,
        "Retrying.\n\nError: ConnectError: [unavailable] upstream connect error"
    );
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::Error { .. })));
}

#[test]
fn questions_and_todos_are_answered_in_cursors_nested_shapes() {
    let questions = Questions::parse(&source("ask_question")).unwrap();
    let asked: Vec<_> = questions
        .canonical()
        .into_iter()
        .map(|q| {
            (
                q.id,
                q.question,
                q.options.into_iter().map(|o| o.label).collect::<Vec<_>>(),
                q.multi_select,
            )
        })
        .collect();
    assert_eq!(
        asked,
        [
            (
                "db".into(),
                "Which database?".into(),
                vec!["Postgres".into(), "SQLite".into()],
                false
            ),
            (
                "extras".into(),
                "Which extras?".into(),
                vec!["Cache".into(), "Queue".into(), "Search".into()],
                true
            ),
        ]
    );
    let answers = Map::from_iter([
        ("db".into(), json!("Postgres")),
        ("extras".into(), json!(["Cache", "Search"])),
    ]);
    assert_eq!(
        questions.reply(Some(answers)),
        (
            serde_json::from_str::<Value>(r#"{"outcome":{"outcome":"answered","answers":[{"questionId":"db","selectedOptionIds":["pg"]},{"questionId":"extras","selectedOptionIds":["cache","search"]}]}}"#).unwrap(),
            Vec::new()
        )
    );
    assert_eq!(
        questions.reply(None),
        (json!({ "outcome": { "outcome": "cancelled" } }), Vec::new())
    );

    let cursor = Cursor::new(&options());
    cursor.update_todos(&source("update_todos"));
    let plan: Vec<_> = cursor
        .update_todos(&source("update_todos_merge"))
        .into_iter()
        .map(|s| (s.step, s.status))
        .collect();
    assert_eq!(
        plan,
        [
            ("Add the migration".into(), PlanStepStatus::Completed),
            ("Wire the repository".into(), PlanStepStatus::Pending)
        ]
    );
}

#[test]
fn subagent_sessions_become_subagent_items_with_their_own_activity() {
    let opts = options();
    let cursor = Cursor::new(&opts);
    let mut state = State::new(crate::ProviderKind::Cursor, opts.cwd.clone());
    let events = turn(
        &cursor,
        &mut state,
        source("subagent_turn")
            .as_array()
            .unwrap()
            .clone()
            .into_iter()
            .map(|n| (n["sessionId"].as_str().unwrap().into(), n["update"].clone())),
    );

    let child = "9e8d7c6b-5a49-4382-a1b0-c9d8e7f6a5b4";
    let mut subagent = Vec::new();
    let mut children = Vec::new();
    for event in &events {
        match event {
            AgentEvent::ItemStarted(i)
            | AgentEvent::ItemUpdated(i)
            | AgentEvent::ItemCompleted(i) => match (&i.content, &i.parent_item_id) {
                (
                    ItemContent::Subagent {
                        agent_type,
                        description,
                        status,
                        model,
                        ..
                    },
                    None,
                ) => {
                    assert_eq!(
                        (&*i.id, &**agent_type, &**description),
                        ("call_task_1", "explore", "Survey the schema")
                    );
                    subagent.push((*status, model.clone()));
                }
                (content, Some(parent)) => {
                    assert_eq!(parent, "call_task_1");
                    children.push((i.id.clone(), content.clone()));
                }
                (content, None) => {
                    assert_ev!(content, ItemContent::AssistantMessage { text, .. } if text == "The schema has one table.")
                }
            },
            AgentEvent::Delta { item_id, .. } => assert!(!item_id.starts_with(child)),
            _ => {}
        }
    }
    assert_eq!(subagent.first(), Some(&(ItemStatus::InProgress, None)));
    assert_eq!(
        subagent.last(),
        Some(&(ItemStatus::Completed, Some("composer-1".into())))
    );
    let texts: Vec<_> = children
        .iter()
        .filter_map(|(_, c)| match c {
            ItemContent::AssistantMessage { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["Looking at the migrations.", "One table: users."]);
    assert!(children.iter().any(|(id, c)| id == &format!("{child}/call_shell_1") && matches!(c, ItemContent::CommandExecution { output, status: ItemStatus::Completed, .. } if output == "0001_init.sql\n")));
    assert!(
        children
            .iter()
            .all(|(id, _)| id.starts_with(&format!("{child}/")))
    );
}

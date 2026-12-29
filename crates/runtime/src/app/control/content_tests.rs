use super::*;
use crate::app::control::tests::{indexed_host, thread_in};
use crate::app::test_support::*;
use agent::test_support::ev;
use agent::{Compaction, ResumeCursor, RewindMode, ThreadItem, TurnRetry};
use control_mcp::{ControlOp, PositionRange};
use serde_json::{Value, json};
use tcode_protocol::{Command, CommandResponse};
use tcode_services::store::Mutation;

struct StoredThread {
    meta: SessionMeta,
    ts: u64,
    rows: Vec<Mutation>,
}

impl StoredThread {
    fn new(id: &str, project: &str) -> Self {
        Self {
            meta: thread_in(id, Path::new("/tmp/synthetic-checkout"), project),
            ts: 1_700_000_000_000,
            rows: Vec::new(),
        }
    }

    fn record(&mut self, event: AgentEvent) -> u64 {
        self.ts += 1_000;
        self.rows
            .push(Mutation::append_event(&self.meta.id, self.ts, &event).unwrap());
        self.rows.len() as u64 - 1
    }

    fn save(&mut self, store: &SessionStore) {
        let mut rows = vec![Mutation::upsert_meta(self.meta.clone())];
        rows.append(&mut self.rows);
        store.apply(&rows).unwrap();
    }

    fn turn(&mut self, n: usize, prompt: &str, reply: &str) -> (u64, u64) {
        let user = self.record(ev::user(&format!("u{n}"), prompt));
        self.record(ev::turn_started(&format!("turn-{n}")));
        self.record(AgentEvent::TurnCheckpoint {
            turn_id: format!("turn-{n}"),
            checkpoint_id: format!("cp-{n}"),
        });
        let assistant = self.record(ev::assistant(&format!("a{n}"), reply));
        self.record(ev::turn_done(&format!("turn-{n}")));
        (user, assistant)
    }
}

fn cmd_fail(id: &str, command: &str, output: String) -> AgentEvent {
    ev::completed(ThreadItem {
        id: id.into(),
        parent_item_id: None,
        content: ItemContent::CommandExecution {
            command: command.into(),
            input: Vec::new(),
            output,
            exit_code: Some(1),
            status: agent::ItemStatus::Failed,
        },
    })
}

fn host(store: &TestStore, threads: Vec<&mut StoredThread>) -> (TestAppContext, TestEntity) {
    for t in threads {
        t.save(store);
    }
    let mut cx = TestAppContext::default();
    let (state, _providers) = indexed_host(&mut cx, store);
    (cx, state)
}

fn call(state: &TestEntity, cx: &mut TestAppContext, tool: &str, params: Value) -> Value {
    let op = match tool {
        "read" => ControlOp::Read(serde_json::from_value(params).unwrap()),
        "outline" => ControlOp::Outline(serde_json::from_value(params).unwrap()),
        "search_in_item" => ControlOp::SearchInItem(serde_json::from_value(params).unwrap()),
        _ => unreachable!("{tool}"),
    };
    state.control_op(cx, "caller", op).unwrap()
}

fn unfenced(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[1..lines.len() - 1].join("\n")
}

fn texts(answer: &Value) -> Vec<&str> {
    answer["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["text"].as_str().unwrap())
        .collect()
}

#[test]
fn original_entries_are_read_by_anchor_after_compaction_rewind_retry_and_fork() {
    let store = TestStore::new("tcode-control-content-anchors");
    let (mut caller, mut target) = (
        StoredThread::new("caller", "p"),
        StoredThread::new("target", "p"),
    );
    let detail = "thread 'flaky' panicked at tests/sync.rs:41: lock poisoned by worker 3";
    let user = target.record(ev::user("u1", "Why is the sync test flaky?"));
    target.record(ev::turn_started("turn-1"));
    target.record(AgentEvent::TurnCheckpoint {
        turn_id: "turn-1".into(),
        checkpoint_id: "cp-1".into(),
    });
    let run = target.record(cmd_fail(
        "c1",
        "cargo test sync",
        format!("running 1 test\n{detail}\n"),
    ));
    target.record(ev::assistant("a1", "Worker 3 poisons the lock."));
    target.record(ev::turn_done("turn-1"));
    target.record(AgentEvent::ContextCompacted(Compaction {
        trigger: Some("auto".into()),
        ..Default::default()
    }));
    let (rewound, _) = target.turn(2, "Try a mutex", "Switched to a mutex.");
    target.record(AgentEvent::RewindCompleted {
        checkpoint_id: "cp-2".into(),
        mode: RewindMode::Conversation,
        prefill: None,
        prefill_attachments: Vec::new(),
        later_history: agent::LaterHistory::Truncated,
        files: None,
        incomplete: None,
        undo_token: None,
    });
    let (_, retried) = target.turn(3, "Try a channel", "Working on it.");
    target.record(AgentEvent::TurnRetry {
        retry: Some(TurnRetry {
            turn_id: "turn-3".into(),
            retry_at: None,
        }),
    });
    target.record(AgentEvent::TurnRetry { retry: None });
    target.meta.resume_cursor = Some(ResumeCursor(json!({ "session_id": "native" })));

    let mut target2 = StoredThread::new("target2", "p");
    target2.turn(
        1,
        "Why is the sync test flaky?",
        "Worker 3 poisons the lock.",
    );
    let (prompt2, reply2) = target2.turn(2, "Try a mutex", "Switched to a mutex.");
    target2.record(AgentEvent::RewindCompleted {
        checkpoint_id: "cp-2".into(),
        mode: RewindMode::Conversation,
        prefill: None,
        prefill_attachments: Vec::new(),
        later_history: agent::LaterHistory::HiddenUntilNextSend,
        files: None,
        incomplete: None,
        undo_token: Some("revert".into()),
    });
    target2.record(AgentEvent::RewindUndone {
        checkpoint_id: "cp-2".into(),
    });

    let (mut cx, state) = host(&store, vec![&mut caller, &mut target, &mut target2]);
    let read_four = |cx: &mut TestAppContext, thread: &str| {
        call(
            &state,
            cx,
            "read",
            json!({ "anchors": [format!("{thread}#{user}"), format!("{thread}#{run}"), format!("{thread}#{retried}"), format!("{thread}#{rewound}")] }),
        )
    };
    let answer = read_four(&mut cx, "target");
    let entries = texts(&answer);
    assert_eq!(entries.len(), 3, "{answer:#}");
    assert!(entries[0].contains("Why is the sync test flaky?"));
    assert!(entries[1].contains(detail));
    assert!(
        entries[1]
            .lines()
            .next()
            .unwrap()
            .contains(&format!("quoted data: #{run} "))
    );
    assert!(entries[2].contains("Working on it."));
    assert!(answer["omitted"].is_string());

    for (anchor, text) in [(prompt2, "Try a mutex"), (reply2, "Switched to a mutex.")] {
        let answer = call(
            &state,
            &mut cx,
            "read",
            json!({ "anchors": [format!("target2#{anchor}")] }),
        );
        let entries = texts(&answer);
        assert_eq!(entries.len(), 1, "target2#{anchor}: {answer:#}");
        assert!(entries[0].contains(text), "target2#{anchor}: {answer:#}");
    }

    let outline = call(&state, &mut cx, "outline", json!({ "thread_id": "target" }));
    let turns = outline["turns"].as_array().unwrap();
    assert_eq!(turns[0]["start_anchor"], format!("target#{user}"));
    let markers: Vec<&str> = turns
        .iter()
        .flat_map(|t| t["markers"].as_array().into_iter().flatten())
        .map(|m| m["kind"].as_str().unwrap())
        .collect();
    assert!(
        markers.contains(&"context_compacted") && markers.contains(&"rewind"),
        "{outline:#}"
    );

    let CommandResponse::SessionId(Some(fork)) = state.cmd_ok(
        &mut cx,
        Command::ForkThread {
            id: "target".into(),
            at: None,
        },
    ) else {
        panic!("expected fork session id");
    };
    assert_ne!(fork, "target");
    let forked = read_four(&mut cx, &fork);
    assert_eq!(
        texts(&forked)
            .iter()
            .map(|t| unfenced(t))
            .collect::<Vec<_>>(),
        entries.iter().map(|t| unfenced(t)).collect::<Vec<_>>()
    );
}

#[test]
fn reading_a_very_long_thread_stays_within_budget_and_says_what_it_left_out() {
    let store = TestStore::new("tcode-control-content-budget");
    let (mut caller, mut target) = (
        StoredThread::new("caller", "p"),
        StoredThread::new("target", "p"),
    );
    let first = target.record(ev::user("u0", "Build everything"));
    let log: String = (0..4_000)
        .map(|l| format!("compiling crate {l}\n"))
        .collect();
    let run = target.record(cmd_fail("c0", "cargo build", log));
    target.record(ev::turn_done("turn-0"));
    for n in 1..160 {
        target.turn(
            n,
            &format!("Question {n} about the build cache and its eviction policy"),
            &format!("Answer {n}: the cache keeps outputs until the disk budget is reached."),
        );
    }
    let (mut cx, state) = host(&store, vec![&mut caller, &mut target]);

    let answer = call(
        &state,
        &mut cx,
        "read",
        json!({ "from": format!("target#{first}") }),
    );
    let size = serde_json::to_vec(&answer).unwrap().len();
    assert!(size <= 32 * 1024, "{size} bytes");
    assert!(answer["omitted"].is_string());
    let output = &answer["entries"][1];
    assert_eq!(output["anchor"], format!("target#{run}"));
    let cursor = output["truncated"]["cursor"].as_str().unwrap().to_owned();
    assert!(cursor.starts_with(&format!("target#{run}@")), "{cursor}");
    let text = output["text"].as_str().unwrap();
    assert!(text.contains("compiling crate 0\n") && text.contains("compiling crate 3999"));

    let continued = call(
        &state,
        &mut cx,
        "read",
        json!({ "cursor": cursor, "max_bytes": 1_000_000 }),
    );
    assert!(serde_json::to_vec(&continued).unwrap().len() <= 32 * 1024);
    let head = text.split("\n[… ").next().unwrap();
    let last_shown: usize = head
        .rsplit_once("compiling crate ")
        .unwrap()
        .1
        .trim()
        .parse()
        .unwrap();
    assert!(
        continued["omitted"].to_string().contains("1000000 lowered"),
        "{}",
        continued["omitted"]
    );
    let whole = call(
        &state,
        &mut cx,
        "read",
        json!({ "anchors": [format!("target#{first}")], "max_bytes": 1_000_000 }),
    );
    assert!(whole.get("omitted").is_none(), "{whole:#}");
    let body = unfenced(continued["entries"][0]["text"].as_str().unwrap());
    assert!(body.starts_with(&format!("compiling crate {}\n", last_shown + 1)));

    let outline = call(
        &state,
        &mut cx,
        "outline",
        json!({ "thread_id": "target", "level": "segments" }),
    );
    assert!(serde_json::to_vec(&outline).unwrap().len() <= 32 * 1024);
    assert!(outline["omitted"].is_string());
    assert_eq!(
        outline["turns"].as_array().unwrap().last().unwrap()["turn"],
        159
    );
}

#[test]
fn a_discussion_outline_shows_each_turns_conclusion() {
    let store = TestStore::new("tcode-control-content-discussion");
    let (mut caller, mut target) = (
        StoredThread::new("caller", "p"),
        StoredThread::new("target", "p"),
    );
    target.turn(1, "Which store should the index use?", "## Decision: SQLite\nIt is already embedded and handles the write rate.\n\nDetails follow.");
    let (_, last) = target.turn(
        2,
        "And for search?",
        "## Conclusion\nSubstring search over the same tables; no vectors.",
    );
    let settled = target.ts / 1000 + 60;
    target.meta.settled_at = Some(settled);
    target.meta.unsettled_at = Some(settled + 60);
    let (mut cx, state) = host(&store, vec![&mut caller, &mut target]);

    let outline = call(
        &state,
        &mut cx,
        "outline",
        json!({ "thread_id": "target", "level": "coarse" }),
    );
    let turns = outline["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0]["headings"], json!(["Decision: SQLite"]));
    assert!(
        turns[0]["assistant_head"]
            .as_str()
            .unwrap()
            .contains("already embedded")
    );
    assert_eq!(turns[1]["headings"], json!(["Conclusion"]));
    assert_eq!(
        outline["lifecycle"],
        json!([
            { "kind": "settled", "at": settled * 1000, "after": format!("target#{last}") },
            { "kind": "unsettled", "at": (settled + 60) * 1000, "after": format!("target#{last}") },
        ])
    );
    assert_eq!(outline["as_of_position"], last + 1);

    let range = call(
        &state,
        &mut cx,
        "outline",
        json!({ "thread_id": "target", "range": serde_json::to_value(PositionRange { from: 0, to: 5 }).unwrap() }),
    );
    assert_eq!(range["turns"].as_array().unwrap().len(), 1);
}

#[test]
fn search_in_item_finds_an_error_inside_a_large_output() {
    let store = TestStore::new("tcode-control-content-search");
    let (mut caller, mut target) = (
        StoredThread::new("caller", "p"),
        StoredThread::new("target", "p"),
    );
    let mut output: String = (1..=30_000)
        .map(|l| format!("test case {l} ok\n"))
        .collect();
    output.push_str("AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE\n");
    output.push_str("error[E0599]: no method named `flush` found for `Sink`\n");
    output.push_str("  --> src/sink.rs:12:9\n");
    let run = target.record(cmd_fail("c1", "cargo test", output));
    let (mut cx, state) = host(&store, vec![&mut caller, &mut target]);

    let answer = call(
        &state,
        &mut cx,
        "search_in_item",
        json!({ "anchor": format!("target#{run}"), "query": "error[E0599]", "context_lines": 1 }),
    );
    assert_eq!(
        (&answer["total_lines"], &answer["redacted"]),
        (&json!(30_003), &json!(1))
    );
    let hits = answer["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["line_no"], 30_002);
    let excerpt = hits[0]["excerpt"].as_str().unwrap();
    assert!(
        excerpt.contains("src/sink.rs:12:9") && excerpt.contains("[redacted]"),
        "{excerpt}"
    );
    assert!(!answer.to_string().contains("AKIAIOSFODNN7EXAMPLE"));

    let answer = call(
        &state,
        &mut cx,
        "search_in_item",
        json!({ "anchor": format!("target#{run}"), "query": "cargo test" }),
    );
    let hits = answer["hits"].as_array().unwrap();
    assert_eq!(
        (hits.len(), &hits[0]["part"], &hits[0]["line_no"]),
        (1, &json!("command"), &json!(1))
    );
}

#[test]
fn search_in_item_searches_a_long_message_too() {
    let store = TestStore::new("tcode-control-content-search-message");
    let (mut caller, mut target) = (
        StoredThread::new("caller", "p"),
        StoredThread::new("target", "p"),
    );
    let mut reply: String = (1..=400).map(|l| format!("point {l}\n")).collect();
    reply.push_str("五、最近 29 次提交\n");
    let (_, said) = target.turn(1, "Summarise the branch", &reply);
    let (mut cx, state) = host(&store, vec![&mut caller, &mut target]);

    let answer = call(
        &state,
        &mut cx,
        "search_in_item",
        json!({ "anchor": format!("target#{said}"), "query": "最近 29 次提交" }),
    );
    let hits = answer["hits"].as_array().unwrap();
    assert_eq!((hits.len(), &hits[0]["line_no"]), (1, &json!(401)));
}

#[test]
fn a_read_leaves_the_target_untouched() {
    let store = TestStore::new("tcode-control-content-scope");
    let (mut caller, mut target) = (
        StoredThread::new("caller", "a"),
        StoredThread::new("target", "a"),
    );
    let (asked, _) = target.turn(1, "Summarize the release notes", "Summarized.");
    target.meta.settled_at = Some(target.ts / 1000 + 10);
    let (mut cx, state) = host(&store, vec![&mut caller, &mut target]);
    let shown = |cx: &TestAppContext| {
        (
            cx.seen().session("target").cloned(),
            cx.seen().activity("target").cloned(),
        )
    };
    cx.run_until_seen(|v| {
        v.activity("target")
            .is_some_and(|a| a.last_activity_at.is_some())
    });
    let before = shown(&cx);
    let answer = call(
        &state,
        &mut cx,
        "read",
        json!({ "anchors": [format!("target#{asked}")] }),
    );
    assert!(texts(&answer)[0].contains("Summarize the release notes"));
    call(&state, &mut cx, "outline", json!({ "thread_id": "target" }));
    cx.run_until_parked();
    assert!(shown(&cx) == before);
    let QueryResponse::ControlActivity(logged) = state
        .query(
            &mut cx,
            tcode_protocol::Query::ControlActivity {
                limit: 10,
                filter: Default::default(),
            },
        )
        .unwrap()
    else {
        panic!("expected ControlActivity response");
    };
    assert!(logged.entries.is_empty(), "a read is not a write");
}

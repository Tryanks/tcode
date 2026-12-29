use super::*;
use crate::app::control::tests::indexed_host;
use crate::app::test_support::*;
use agent::test_support::ev;
use control_mcp::{SendMessageParams, SendMode};
use serde_json::json;
use tcode_core::control::{ControlScope, FollowUp};
use tcode_services::store::Mutation;

const HOUR_MS: u64 = 3_600_000;

fn stored(
    store: &TestStore,
    id: &str,
    project: &str,
    ended_at: Option<u64>,
    edit: impl FnOnce(&mut SessionMeta),
) {
    store.thread_in(id, ProviderKind::ClaudeCode, project, store.root(), edit);
    if let Some(at) = ended_at {
        store.append_event(id, at, &ev::turn_done("t")).unwrap();
    }
}

fn stored_turn(store: &TestStore, id: &str, ended_at: u64, reply: &str) {
    for (ts, event) in [
        (ended_at - 1000, ev::turn_started("t")),
        (ended_at - 500, ev::assistant("reply", reply)),
        (ended_at, ev::turn_done("t")),
    ] {
        store.append_event(id, ts, &event).unwrap();
    }
}

fn host(cx: &mut TestAppContext, store: &TestStore, active: &[&str]) -> (TestEntity, Providers) {
    let (state, providers) = indexed_host(cx, store);
    cx.run_until_seen(|v| {
        active
            .iter()
            .all(|id| v.activity(id).is_some_and(|a| a.last_activity_at.is_some()))
    });
    (state, providers)
}

fn ids(page: &serde_json::Value, key: &str) -> Vec<String> {
    page[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn list_threads_honours_scope_hides_children_and_archived_and_pages() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-list-threads");
    let now = cx.now_millis();
    stored(&store, "caller", "a", Some(now - 5 * HOUR_MS), |_| {});
    stored(&store, "newest", "a", Some(now - HOUR_MS), |_| {});
    stored(&store, "middle", "a", Some(now - 2 * HOUR_MS), |_| {});
    stored(&store, "settled", "a", Some(now - 3 * HOUR_MS), |m| {
        m.settled_at = Some(now / 1000)
    });
    stored(&store, "child", "a", Some(now - HOUR_MS / 2), |m| {
        m.parent_session_id = Some("caller".into())
    });
    stored(&store, "archived", "a", None, |m| {
        m.created_at = (now - 4 * HOUR_MS) / 1000;
        m.archived_at = Some(now / 1000);
    });
    stored(&store, "elsewhere", "b", Some(now), |_| {});
    let (state, _providers) = host(
        cx,
        &store,
        &[
            "caller",
            "newest",
            "middle",
            "settled",
            "child",
            "elsewhere",
        ],
    );

    let page = state
        .control_op(
            cx,
            "caller",
            ControlOp::ListThreads(ListThreadsParams::default()),
        )
        .unwrap();
    assert_eq!(
        ids(&page, "threads"),
        ["newest", "middle", "settled", "caller"]
    );
    let settled = &page["threads"][2];
    assert_eq!(
        (&settled["state"], &settled["settled_at"]),
        (&json!("settled"), &json!(now / 1000 * 1000)),
        "times are unix ms"
    );

    let filtered = ListThreadsParams {
        include_children: Some(true),
        states: Some(vec![ThreadState::Active, ThreadState::Archived]),
        ..ListThreadsParams::default()
    };
    let page = state
        .control_op(cx, "caller", ControlOp::ListThreads(filtered))
        .unwrap();
    assert_eq!(
        ids(&page, "threads"),
        ["child", "newest", "middle", "archived", "caller"]
    );

    let mut paged = Vec::new();
    let mut cursor = None;
    loop {
        let p = ListThreadsParams {
            limit: Some(1),
            cursor: cursor.clone(),
            ..ListThreadsParams::default()
        };
        let page = state
            .control_op(cx, "caller", ControlOp::ListThreads(p))
            .unwrap();
        paged.extend(ids(&page, "threads"));
        match page["next_cursor"].as_str() {
            Some(next) => cursor = Some(next.to_owned()),
            None => break,
        }
    }
    assert_eq!(paged, ["newest", "middle", "settled", "caller"]);

    let hosted = ListThreadsParams {
        scope: Some(ControlScope::Host),
        ..ListThreadsParams::default()
    };
    let page = state
        .control_op(cx, "caller", ControlOp::ListThreads(hosted))
        .unwrap();
    assert_eq!(ids(&page, "threads")[0], "elsewhere");
}

#[test]
fn get_thread_explains_why_an_unsettled_thread_was_not_auto_settled() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-settlement-explanation");
    let idle_since = cx.now_millis();
    let ended = Some(idle_since);
    stored(&store, "caller", "a", ended, |_| {});
    stored(&store, "idle", "a", ended, |_| {});
    stored(&store, "unsettled", "a", ended, |m| {
        m.settled_override = Some(SettledOverride::Active)
    });
    stored(&store, "pinned", "a", ended, |m| {
        m.pinned_at = Some(idle_since / 1000)
    });
    stored(&store, "follow_up", "a", ended, |m| {
        m.follow_up = Some(FollowUp {
            since: idle_since / 1000,
            note: None,
        })
    });
    stored(&store, "queued", "a", ended, |_| {});
    cx.clock.advance(Duration::from_millis(24 * HOUR_MS));
    let (state, providers) = host(
        cx,
        &store,
        &[
            "caller",
            "idle",
            "unsettled",
            "pinned",
            "follow_up",
            "queued",
        ],
    );
    providers.hold();
    let later = ControlOp::SendMessage(SendMessageParams {
        thread_ids: vec!["queued".into()],
        text: "Pick this up tomorrow".into(),
        mode: Some(SendMode::Schedule {
            at: cx.now_secs() + 24 * 3600,
        }),
        attachments: None,
        request_id: None,
    });
    state.control_op(cx, "caller", later).unwrap();
    let explain = |cx: &mut TestAppContext, id: &str| {
        let op = ControlOp::GetThread(GetThreadParams {
            thread_id: id.into(),
        });
        state.control_op(cx, "caller", op).unwrap()["settlement"].clone()
    };

    let idle = explain(cx, "idle");
    assert_eq!(
        (&idle["would_auto_settle"], &idle["reasons"]),
        (&json!(true), &json!([]))
    );
    assert!(
        idle["due_at"].as_u64().is_some_and(|d| d > cx.now_millis()),
        "{idle}"
    );
    for (id, reason) in [
        ("unsettled", "override_active"),
        ("pinned", "pinned"),
        ("follow_up", "follow_up"),
    ] {
        let ex = explain(cx, id);
        assert_eq!(
            (&ex["would_auto_settle"], &ex["due_at"], &ex["reasons"]),
            (&json!(false), &serde_json::Value::Null, &json!([reason])),
            "{id}"
        );
    }
    let queued = explain(cx, "queued");
    assert_eq!(queued["would_auto_settle"], false);
    assert!(
        queued["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("pending_agent_message")),
        "{queued}"
    );
}

#[test]
fn search_covers_the_scope_and_any_thread_it_names_and_returns_anchors() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-search");
    for (id, project) in [("caller", "a"), ("same", "a"), ("other", "b")] {
        stored(&store, id, project, None, |_| {});
        store.append_event(id, 1, &ev::turn_started("t")).unwrap();
        store
            .append_event(
                id,
                2,
                &ev::assistant("reply", &format!("{id} fixed the needle bug")),
            )
            .unwrap();
    }
    let (state, _providers) = host(cx, &store, &[]);
    let search = |thread_ids: Option<Vec<String>>| {
        ControlOp::Search(SearchParams {
            query: "needle".into(),
            thread_ids,
            limit: Some(200),
            ..SearchParams::default()
        })
    };

    let answer = state.control_op(cx, "caller", search(None)).unwrap();
    let mut anchors: Vec<_> = answer["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["anchor"].as_str().unwrap())
        .collect();
    anchors.sort();
    assert_eq!(
        (&anchors, &answer["total"]),
        (&vec!["caller#1", "same#1"], &json!(2))
    );
    assert!(
        answer["hits"]
            .as_array()
            .unwrap()
            .iter()
            .all(|hit| hit["ts"] == 2),
        "{answer:#}"
    );
    let mut titles: Vec<_> = answer["titles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["thread_id"].as_str().unwrap(), &t["title"]))
        .collect();
    titles.sort_by_key(|(id, _)| *id);
    assert_eq!(
        titles,
        [
            ("caller", &json!("Thread caller")),
            ("same", &json!("Thread same"))
        ]
    );
    assert!(
        answer.get("threads").is_none() && answer.get("omitted").is_none(),
        "the hits give every count, and no limit was in the way: {answer:#}"
    );

    let answer = state
        .control_op(cx, "caller", search(Some(vec!["other".into()])))
        .unwrap();
    assert_eq!(
        (&answer["hits"][0]["anchor"], &answer["total"]),
        (&json!("other#1"), &json!(1))
    );
}

#[test]
fn a_search_can_be_narrowed_to_the_kind_a_hit_prints() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-search-kinds");
    stored(&store, "caller", "a", None, |_| {});
    for event in [
        ev::user("u1", "find the needle"),
        ev::assistant("a1", "a needle"),
        ev::completed(agent::test_support::item::cmd_done(
            "c1",
            "rg needle",
            "",
            Some(0),
        )),
    ] {
        store.append_event("caller", 1, &event).unwrap();
    }
    let (state, _providers) = host(cx, &store, &[]);
    let mut search = |params: serde_json::Value| {
        let op = ControlOp::Search(serde_json::from_value(params).unwrap());
        state.control_op(cx, "caller", op).unwrap()
    };
    let all = search(json!({ "query": "needle" }));
    let hits = all["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 3);
    for hit in hits {
        let narrowed = search(json!({ "query": "needle", "kinds": [hit["kind"]] }));
        assert_eq!(narrowed["hits"], json!([hit]));
    }
}

#[test]
fn a_search_too_large_for_one_answer_fits_and_continues_where_it_stopped() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-search-budget");
    stored(&store, "caller", "a", None, |_| {});
    let threads: usize = 60;
    let turns: usize = 4;
    let mut rows = Vec::new();
    for thread in 0..threads {
        let id = format!("00000000-0000-4000-8000-0000000000{thread:02}");
        stored(&store, &id, "a", None, |m| m.title = "线程标题".repeat(10));
        for n in 0..turns {
            let ts = 10 * n as u64 + 1;
            for (at, event) in [
                (ts, ev::turn_started(&format!("t{n}"))),
                (
                    ts + 1,
                    ev::assistant(
                        &format!("reply-{n}"),
                        &format!("第 {n} 轮提到了 needle {}", "内容".repeat(100)),
                    ),
                ),
                (ts + 2, ev::turn_done("t")),
            ] {
                rows.push(Mutation::append_event(&id, at, &event).unwrap());
            }
        }
    }
    store.apply(&rows).unwrap();
    let (state, _providers) = host(cx, &store, &[]);
    let mut page = |limit: u32, cursor: Option<String>| {
        let op = ControlOp::Search(SearchParams {
            query: "needle".into(),
            limit: Some(limit),
            cursor,
            ..SearchParams::default()
        });
        state.control_op(cx, "caller", op).unwrap()
    };
    let anchors = |page: &serde_json::Value| -> Vec<String> {
        page["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| hit["anchor"].as_str().unwrap().to_owned())
            .collect()
    };

    let first = page(50, None);
    let size = serde_json::to_vec(&first).unwrap().len();
    assert!(size <= 32 * 1024, "{size} bytes");
    let shown = anchors(&first);
    assert!(!shown.is_empty() && shown.len() < 50, "{}", shown.len());
    assert_eq!(first["total"], threads * turns);
    let listed = first["threads"].as_array().unwrap();
    assert!(!listed.is_empty() && listed.len() < threads);
    assert!(listed.last().unwrap().get("turns").is_none(), "{listed:?}");
    assert!(
        shown.iter().all(|anchor| {
            let thread_id = anchor.split('#').next().unwrap();
            listed.iter().any(|thread| thread["thread_id"] == thread_id)
        }),
        "every shown hit's thread is listed with its title: {listed:?}"
    );
    let notes = first["omitted"].to_string();
    assert!(
        notes.contains("threads lists") && notes.contains("turns are listed for the first"),
        "{notes}"
    );

    let lowered = page(200, None)["omitted"].to_string();
    assert!(lowered.contains("limit 200 lowered to 50"), "{lowered}");
    assert!(!notes.contains("lowered"), "{notes}");

    let mut in_order = Vec::new();
    while in_order.len() <= shown.len() {
        let small = page(10, Some(in_order.len().to_string()));
        in_order.extend(anchors(&small));
    }
    assert_eq!(shown, in_order[..shown.len()]);
    let cursor = first["next_cursor"].as_str().unwrap().to_owned();
    let second = page(50, Some(cursor));
    assert_eq!(
        anchors(&second)[0],
        in_order[shown.len()],
        "no hit is skipped"
    );
}

#[test]
fn review_candidates_changes_no_state_and_reports_coverage() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-review");
    let now = cx.now_millis();
    let day = 24 * HOUR_MS;
    let old = now - 40 * day;
    std::fs::create_dir_all(store.root()).unwrap();
    std::fs::write(
        store.root().join("settings.json"),
        r#"{"settlement_automation":"suggest"}"#,
    )
    .unwrap();
    let mut project = Project::from_root(store.root().clone());
    project.id = "a".into();
    store.upsert_project(&project).unwrap();
    stored(&store, "caller", "a", Some(now), |_| {});
    stored(&store, "forgotten", "a", None, |_| {});
    stored_turn(
        &store,
        "forgotten",
        old,
        "Next step is wiring the importer.",
    );
    stored(&store, "unsettled", "a", None, |m| {
        m.settled_override = Some(SettledOverride::Active)
    });
    stored_turn(&store, "unsettled", now - 2 * day, "Still looking.");
    stored(&store, "long_settled", "a", Some(old), |m| {
        m.settled_at = Some(old / 1000)
    });
    stored(&store, "child", "a", Some(old), |m| {
        m.parent_session_id = Some("forgotten".into())
    });
    stored(&store, "blank", "a", None, |m| {
        m.created_at = (old - day) / 1000
    });
    let active = ["caller", "forgotten", "unsettled", "long_settled", "child"];
    let (state, _providers) = host(cx, &store, &active);
    let snapshot = |cx: &TestAppContext| {
        let mut threads: Vec<SessionMeta> = cx.seen().sessions().cloned().collect();
        threads.sort_by(|a, b| a.id.cmp(&b.id));
        (threads, active.map(|id| cx.seen().activity(id).cloned()))
    };
    let before = snapshot(cx);

    let review = state
        .control_op(
            cx,
            "caller",
            ControlOp::ReviewCandidates(ReviewCandidatesParams::default()),
        )
        .unwrap();
    cx.run_until_parked();
    assert!(snapshot(cx) == before, "a review changes no state");

    assert_eq!(
        ids(&review, "candidates"),
        ["unsettled", "forgotten", "blank"]
    );
    let unsettled = &review["candidates"][0];
    assert_eq!(unsettled["manual_unsettle"], true);
    assert!(
        unsettled["settlement"]["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("override_active"))
    );
    let forgotten = &review["candidates"][1];
    assert_eq!(forgotten["idle_days"], 40);
    assert!(
        forgotten["last_turn"]["assistant_message"]
            .as_str()
            .unwrap()
            .contains("Next step is wiring the importer.")
    );
    let collapsed: Vec<_> = review["collapsed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["id"].as_str().unwrap(), r["reason"].as_str().unwrap()))
        .collect();
    assert_eq!(collapsed, [("caller", "just_active")]);
    assert_eq!(
        (
            &review["coverage"]["projects"],
            &review["coverage"]["threads"],
            &review["coverage"]["subagents"],
            &review["coverage"]["without_enough_data"]
        ),
        (&json!(1), &json!(6), &json!(1), &json!(1))
    );
}

#[test]
fn review_candidates_shortens_long_last_messages_before_leaving_threads_out() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-review-long");
    let now = cx.now_millis();
    let old = now - 40 * 24 * HOUR_MS;
    std::fs::create_dir_all(store.root()).unwrap();
    std::fs::write(
        store.root().join("settings.json"),
        r#"{"settlement_automation":"suggest"}"#,
    )
    .unwrap();
    let mut project = Project::from_root(store.root().clone());
    project.id = "a".into();
    store.upsert_project(&project).unwrap();
    stored(&store, "caller", "a", Some(now), |_| {});
    stored(&store, "brief", "a", None, |_| {});
    stored_turn(&store, "brief", old, "A short reply, whole.");
    let long: Vec<String> = (0..12).map(|n| format!("long{n:02}")).collect();
    for id in &long {
        stored(&store, id, "a", None, |_| {});
        let reply = format!("{}conclusion of {id}", "a line of the reply\n".repeat(300));
        stored_turn(&store, id, old, &reply);
    }
    let mut active = vec!["caller", "brief"];
    active.extend(long.iter().map(String::as_str));
    let (state, _providers) = host(cx, &store, &active);

    let review = state
        .control_op(
            cx,
            "caller",
            ControlOp::ReviewCandidates(ReviewCandidatesParams::default()),
        )
        .unwrap();
    assert!(
        review.to_string().len() <= 40 * 1024,
        "{}",
        review.to_string().len()
    );
    let candidates = review["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 13);
    for candidate in candidates {
        let id = candidate["id"].as_str().unwrap();
        let message = candidate["last_turn"]["assistant_message"]
            .as_str()
            .unwrap();
        if id == "brief" {
            assert!(
                message.contains("quoted data: last assistant message of brief ")
                    && message.contains("A short reply, whole."),
                "{message}"
            );
        } else {
            assert!(
                message.contains(&format!(
                    "quoted data: end of the last assistant message of {id} "
                )) && message.contains(&format!("conclusion of {id}"))
                    && message.len() < 2000,
                "{message}"
            );
        }
    }
    let omitted = review["omitted"].as_array().unwrap();
    assert!(
        omitted.len() == 1
            && omitted[0]
                .as_str()
                .unwrap()
                .starts_with("last assistant messages longer than "),
        "{omitted:?}"
    );
}

#[test]
fn get_settings_leaves_out_env_values_unknown_keys_and_tokens() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-get-settings");
    stored(&store, "caller", "p", None, |_| {});
    let mut settings = Settings::default();
    settings.profiles.insert(
        "team".into(),
        tcode_core::settings::ProviderProfile {
            kind: ProviderKind::Codex,
            settings: tcode_core::settings::ProviderSettings {
                env: vec![tcode_core::settings::EnvVar {
                    name: "BASE_URL".into(),
                    value: "https://private-endpoint.invalid".into(),
                    sensitive: false,
                }],
                ..tcode_core::settings::ProviderSettings::default()
            },
        },
    );
    settings.browser.home_url =
        Some("https://example.invalid/?t=ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghij".into());
    settings
        .unknown
        .insert("future_secret".into(), json!("from a newer build"));
    tcode_services::settings::SettingsStore::new(store.root().clone())
        .save(&settings)
        .unwrap();
    let (state, _providers) = host(cx, &store, &[]);

    let answer = state
        .control_op(cx, "caller", ControlOp::GetSettings(Default::default()))
        .unwrap();
    let text = answer.to_string();
    assert!(
        !text.contains("private-endpoint")
            && !text.contains("future_secret")
            && !text.contains("ghp_ABCDEF"),
        "{text}"
    );
    assert_eq!(
        (
            &answer["settings"]["profiles"]["team"]["env"][0]["name"],
            &answer["redacted"]
        ),
        (&json!("BASE_URL"), &json!(1))
    );
}

#[test]
fn get_settings_gives_visit_times_only_by_key_and_names_the_keys_it_has() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-get-settings-visits");
    stored(&store, "caller", "p", None, |_| {});
    let mut settings = Settings::default();
    settings.last_visited.insert("caller".into(), 7);
    settings.last_project_id = Some("p".into());
    settings
        .unknown
        .insert("future".into(), json!("from a newer build"));
    tcode_services::settings::SettingsStore::new(store.root().clone())
        .save(&settings)
        .unwrap();
    let (state, _providers) = host(cx, &store, &[]);

    let answer = state
        .control_op(cx, "caller", ControlOp::GetSettings(Default::default()))
        .unwrap();
    assert_eq!(
        (
            &answer["settings"]["last_visited"],
            &answer["settings"]["last_project_id"],
            &answer["omitted"]
        ),
        (
            &json!(null),
            &json!("p"),
            &json!(["1 settings keys this build does not know"])
        )
    );

    let mut asked = |key: &str| {
        state.control_op(
            cx,
            "caller",
            ControlOp::GetSettings(GetSettingsParams {
                keys: Some(vec![key.into()]),
            }),
        )
    };
    assert_eq!(
        asked("last_visited").unwrap()["settings"],
        json!({"last_visited": {"caller": 7}})
    );
    let refusal = asked("no_such_key").unwrap_err();
    assert!(
        refusal.starts_with("unknown settings keys: no_such_key; the keys are: ")
            && refusal.contains("last_visited"),
        "{refusal}"
    );
}

#[test]
fn get_settings_shows_each_plugins_state() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-get-plugins");
    stored(&store, "caller", "p", None, |_| {});
    let (state, _providers) = host(cx, &store, &[]);
    state.patch(cx, SettingsPatch::VisualizeEnabled(false));

    let answer = state
        .control_op(
            cx,
            "caller",
            ControlOp::GetSettings(GetSettingsParams {
                keys: Some(vec!["tcode_plugins".into()]),
            }),
        )
        .unwrap();
    assert_eq!(
        answer["settings"],
        json!({"tcode_plugins": {"visualize": false, "terminal": true}})
    );
}

#[test]
fn list_threads_says_which_threads_run_or_wait() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-list-status");
    for id in ["caller", "running", "asking"] {
        store.thread_in(id, ProviderKind::ClaudeCode, "a", store.root(), |_| {});
    }
    let (state, providers) = indexed_host(cx, &store);
    first_turn(&state, cx, &providers, "running", 0);
    let asking = first_turn(&state, cx, &providers, "asking", 1);
    asking.play([AgentEvent::UserInputRequested {
        request_id: "q".into(),
        parent_item_id: None,
        questions: Vec::new(),
        delivery: agent::UserInputDelivery::Blocking,
    }]);
    asking.fence(cx, "asking");
    let page = state
        .control_op(
            cx,
            "caller",
            ControlOp::ListThreads(ListThreadsParams::default()),
        )
        .unwrap();
    let status: BTreeMap<&str, Option<&str>> = page["threads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["id"].as_str().unwrap(), row["status"].as_str()))
        .collect();
    assert_eq!(
        status,
        BTreeMap::from([
            ("asking", Some("waiting_for_input")),
            ("caller", None),
            ("running", Some("running")),
        ])
    );
}

#[test]
fn get_thread_anchors_the_last_reply_and_counts_the_children_it_does_not_list() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-last-reply");
    let now = cx.now_millis();
    stored(&store, "caller", "a", None, |_| {});
    stored(&store, "lead", "a", None, |_| {});
    stored_turn(&store, "lead", now - 60_000, "The build passes");
    for event in [ev::turn_started("late"), ev::turn_done("late")] {
        store.append_event("lead", now, &event).unwrap();
    }
    for n in 0..5 {
        stored(&store, &format!("child-{n}"), "a", None, |m| {
            m.parent_session_id = Some("lead".into())
        });
    }
    let (state, _providers) = host(cx, &store, &["lead"]);
    let op = ControlOp::GetThread(GetThreadParams {
        thread_id: "lead".into(),
    });
    let thread = state.control_op(cx, "caller", op).unwrap();
    let lineage = &thread["lineage"];
    assert_eq!(
        (
            lineage["children"].as_array().unwrap().len(),
            &lineage["children_total"]
        ),
        (3, &json!(5))
    );
    let read = ControlOp::Read(control_mcp::ReadParams {
        anchors: Some(vec![thread["last_reply"].as_str().unwrap().into()]),
        ..Default::default()
    });
    let entry = state.control_op(cx, "caller", read).unwrap()["entries"][0].clone();
    assert!(
        entry["text"].as_str().unwrap().contains("The build passes"),
        "{entry}"
    );
}

#[test]
fn get_thread_gives_the_settlement_rule_only_where_the_project_overrides_it() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-settlement-rule");
    let mut settings = Settings::default();
    settings.project_settlement_overrides.insert(
        "own".into(),
        tcode_core::settings::ProjectSettlementSettings {
            auto_settle_on_merge: Some(false),
            ..Default::default()
        },
    );
    store.save_settings(&settings);
    stored(&store, "default", "a", None, |_| {});
    stored(&store, "overridden", "own", None, |_| {});
    let (state, _providers) = host(cx, &store, &[]);
    let mut rule = |id: &str| {
        let op = ControlOp::GetThread(GetThreadParams {
            thread_id: id.into(),
        });
        state.control_op(cx, "default", op).unwrap()["settlement"]["rule"]["on_merge_source"]
            .clone()
    };
    assert_eq!(rule("default"), json!(null));
    assert_eq!(rule("overridden"), json!("project"));
}

#[test]
fn get_pull_request_finds_a_link_however_its_url_is_capitalised() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-pull-request-case");
    stored(&store, "caller", "a", None, |m| {
        tcode_core::pull_request::link_pull_request(
            &mut m.pull_requests,
            PullRequestKey::new("github.com", "sample/project", 7),
            "https://github.com/sample/project/pull/7".into(),
            tcode_core::pull_request::PullRequestSource::Manual,
            1,
            true,
        );
    });
    let (state, _providers) = host(cx, &store, &[]);
    let op = ControlOp::GetPullRequest(GetPullRequestParams {
        thread_id: "caller".into(),
        key: "https://github.com/Sample/Project/pull/7".into(),
    });
    let found = state.control_op(cx, "caller", op).unwrap();
    assert_eq!(found["key"], "github.com/sample/project#7");
}

#[test]
fn list_projects_names_a_project_only_when_its_folder_does_not() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-project-names");
    for (id, name) in [("plain", "plain"), ("renamed", "My project")] {
        let mut project = tcode_core::project::Project::from_root(store.root().join(id));
        project.id = id.into();
        project.name = name.into();
        store.upsert_project(&project).unwrap();
    }
    stored(&store, "caller", "plain", None, |_| {});
    let (state, _providers) = host(cx, &store, &[]);
    let listed = state
        .control_op(cx, "caller", ControlOp::ListProjects(Default::default()))
        .unwrap();
    let names: BTreeMap<&str, Option<&str>> = listed["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["id"].as_str().unwrap(), row["name"].as_str()))
        .collect();
    assert_eq!(
        names,
        BTreeMap::from([("plain", None), ("renamed", Some("My project"))])
    );
}

#[test]
fn list_providers_gives_quotas_alone_when_asked_and_no_probe_details() {
    let cx = &mut TestAppContext::default();
    let store = TestStore::new("tcode-control-provider-usage");
    stored(&store, "caller", "a", None, |_| {});
    let (state, _providers) = host(cx, &store, &[]);
    let profile = Settings::builtin_profile_id(ProviderKind::Codex).to_owned();
    state.update(cx, |state, _| {
        state.providers.provider_snapshots.insert(
            profile.clone(),
            ProviderSnapshot {
                checked_at: Some(5),
                binary: Some("/opt/bin/codex".into()),
                auth: Some(tcode_core::provider_status::ProviderAuth {
                    status: tcode_core::provider_status::AuthStatus::Authenticated,
                    label: Some("Pro".into()),
                    email: Some("one@example.com".into()),
                }),
                ..Default::default()
            },
        );
        state.providers.provider_usage.insert(
            profile.clone(),
            ProviderUsage {
                windows: vec![tcode_core::usage::UsageWindow {
                    kind: tcode_core::usage::UsageWindowKind::Weekly,
                    scope: None,
                    used_percent: 40.0,
                    resets_at: Some(1_800_000_000),
                }],
                ..Default::default()
            },
        );
    });
    let mut codex = |usage_only| {
        let op = ControlOp::ListProviders(ListProvidersParams { usage_only });
        let listed = state.control_op(cx, "caller", op).unwrap();
        listed["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|provider| provider["kind"] == "codex")
            .unwrap()
            .clone()
    };
    let status = codex(None)["profiles"][0]["status"].clone();
    assert_eq!(status["auth"]["email"], "one@example.com");
    assert_eq!(
        (status.get("binary"), status.get("checked_at")),
        (None, None)
    );

    let quota = codex(Some(true));
    assert_eq!(
        quota.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["kind", "profiles"]
    );
    let row = &quota["profiles"][0];
    assert_eq!(
        (&row["email"], &row["usage"]["windows"][0]["resets_at"]),
        (&json!("one@example.com"), &json!(1_800_000_000_000_u64))
    );
    assert_eq!(row.get("status"), None);
}

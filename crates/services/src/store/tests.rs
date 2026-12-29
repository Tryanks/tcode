use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::atomic::AtomicBool;

use agent::test_support::{ev, item};
use agent::{ItemContent, ItemStatus, ProviderCommand, ProviderCommandKind, TurnStatus};
use tcode_core::project::SettledOverride;

use super::*;

struct DataDir(PathBuf);

impl DataDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("tcode-store-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn store(&self) -> SessionStore {
        SessionStore::open_at(self.0.clone()).unwrap()
    }

    fn migrated(&self) -> SessionStore {
        let store = self.store();
        assert_eq!(migrate(&store).unwrap(), Migration::Completed);
        store
    }
}

impl Drop for DataDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn migrate(store: &SessionStore) -> io::Result<Migration> {
    store.migrate(|_| {}, &AtomicBool::new(false))
}

fn meta_at(id: &str, cwd: impl Into<PathBuf>) -> SessionMeta {
    let mut m = SessionMeta::new(ProviderKind::Codex, cwd.into(), None);
    m.id = id.into();
    m
}

fn write_files(root: &Path, files: &[(&str, &[u8])]) {
    for (rel, bytes) in files {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }
}

const MIXED_LOG: &[u8] = b"{\"type\":\"turn_started\",\"turn_id\":\"legacy\"}\n\
{\"ts\":1500,\"event\":{\"type\":\"item_completed\",\"id\":\"spawn:text-1\",\"parent_item_id\":\"spawn\",\"content\":{\"kind\":\"assistant_message\",\"text\":\"child reply\"}}}\n\
{\"ts\":2000,\"event\":{\"type\":\"turn_completed\",\"turn_id\":\"legacy\",\"status\":\"completed\",\"usage\":null}}\r\n\
\n\
{not valid json}\n\
\xff\xfe{\"type\":\"turn_started\",\"turn_id\":\"not-utf8\"}\n\
{\"ts\":2500,\"event\":{\"type\":\"turn_started\",\"turn_id\":\"second\"}}\n\
{\"type\":\"turn_started";

const SUBAGENT_ROW: &str = "{\"ts\":1500,\"event\":{\"type\":\"item_completed\",\"id\":\"spawn:text-1\",\"parent_item_id\":\"spawn\",\"content\":{\"kind\":\"assistant_message\",\"text\":\"child reply\"}}}";
const ORPHAN_LOG: &[u8] =
    b"{\"ts\":1,\"event\":{\"type\":\"turn_started\",\"turn_id\":\"orphan\"}}\n";
const LEGACY_FILES: [&str; 4] = [
    "sessions.json",
    "mixed.jsonl",
    "empty.jsonl",
    "orphan.jsonl",
];
const LEGACY_DIR_NAME: &str = "legacy";

fn legacy_index() -> serde_json::Value {
    serde_json::json!({
        "projects": [{"id": "p1", "name": "alpha", "root": "/work/alpha", "created_at": 1}],
        "sessions": [
            {
                "id": "mixed", "title": "Mixed", "provider": "codex", "cwd": "/work/alpha",
                "project_id": "p1", "created_at": 1, "updated_at": 30, "forked_from": "source",
                "checkpoints": [{"turn": 2, "commit": "deadbeef", "event_offset": 7}],
                "control_grant": {"scope": "host", "tiers": ["observe", "organize", "operate"], "categories": ["delete"]},
                "control_grant_requests": [{"id": "r1", "reason": "clean up", "requested_at": 5, "grant": {"scope": "project", "tiers": [], "categories": ["terminal"]}}],
                "references": [{"thread_id": "empty", "by": "user", "created_at": 3, "boundary_notice": true}]
            },
            {
                "id": "empty", "title": "Empty", "provider": "claude_code",
                "cwd": "/work/beta", "created_at": 2, "updated_at": 20, "settled_at": 15
            }
        ]
    })
}

fn write_legacy_fixture(root: &Path) {
    let index = legacy_index().to_string();
    write_files(
        root,
        &[
            ("sessions.json", index.as_bytes()),
            ("mixed.jsonl", MIXED_LOG),
            ("empty.jsonl", b""),
            ("orphan.jsonl", ORPHAN_LOG),
        ],
    );
}

fn turn_ids(events: &[StoredEvent]) -> Vec<(Option<u64>, String)> {
    events
        .iter()
        .map(|s| {
            let id = match &s.event {
                AgentEvent::TurnStarted { turn_id } => format!("started {turn_id}"),
                AgentEvent::TurnCompleted {
                    turn_id,
                    status: TurnStatus::Completed,
                    ..
                } => format!("completed {turn_id}"),
                AgentEvent::UnreadableRecord { line } => format!("unreadable {line}"),
                other => format!("{other:?}"),
            };
            (s.ts, id)
        })
        .collect()
}

fn assert_fixture_migrated(store: &SessionStore, root: &Path) {
    let file = store.read_file().unwrap();
    assert_eq!(
        (file.projects.len(), file.projects[0].id.as_str()),
        (2, "p1")
    );
    let derived = &file.projects[1];
    assert_eq!(
        (derived.root.as_path(), derived.name.as_str()),
        (Path::new("/work/beta"), "beta")
    );
    let metas: Vec<_> = file
        .sessions
        .iter()
        .map(|m| (m.id.as_str(), m.project_id.as_deref()))
        .collect();
    assert_eq!(
        metas,
        [("mixed", Some("p1")), ("empty", Some(derived.id.as_str()))]
    );
    let (mixed_meta, empty_meta) = (&file.sessions[0], &file.sessions[1]);
    assert_eq!(
        (
            mixed_meta.title.as_str(),
            mixed_meta.archived_at,
            mixed_meta.settled_override
        ),
        ("Mixed", None, None)
    );
    assert_eq!(
        (empty_meta.settled_at, empty_meta.settled_override),
        (Some(15), Some(SettledOverride::Settled))
    );

    assert_eq!(store.read_event_log("mixed").unwrap(), MIXED_LOG);
    assert_eq!(store.read_event_log("orphan").unwrap(), ORPHAN_LOG);
    assert!(store.read_event_log("empty").unwrap().is_empty());
    let mixed = store.read_events("mixed").unwrap();
    assert_eq!(
        turn_ids(&mixed),
        [
            (None, "started legacy".into()),
            (Some(1500), format!("unreadable {SUBAGENT_ROW}")),
            (Some(2000), "completed legacy".into()),
            (None, "unreadable {not valid json}".into()),
            (
                None,
                "unreadable \u{FFFD}\u{FFFD}{\"type\":\"turn_started\",\"turn_id\":\"not-utf8\"}"
                    .into()
            ),
            (Some(2500), "started second".into()),
            (None, "unreadable {\"type\":\"turn_started".into()),
        ]
    );
    let timeline = tcode_core::session::Timeline::fold_events(mixed);
    let shown: Vec<_> = timeline
        .entries
        .iter()
        .filter_map(|e| match &e.content {
            tcode_core::session::EntryContent::Unreadable { line } => Some((e.turn, line.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        shown,
        [
            (0, SUBAGENT_ROW),
            (0, "{not valid json}"),
            (
                0,
                "\u{FFFD}\u{FFFD}{\"type\":\"turn_started\",\"turn_id\":\"not-utf8\"}"
            ),
            (1, "{\"type\":\"turn_started"),
        ]
    );
    let md = crate::export::render_thread(
        store,
        &file.sessions[0],
        tcode_protocol::ThreadExportFormat::Markdown,
    )
    .unwrap();
    assert!(String::from_utf8(md).unwrap().contains("Mixed"));
    assert_eq!(
        turn_ids(&store.read_events("orphan").unwrap()),
        [(Some(1), "started orphan".into())]
    );

    for name in LEGACY_FILES {
        assert!(!root.join(name).exists(), "{name} left in the data dir");
    }
    for leftover in [
        LEGACY_DIR_NAME,
        "tcode.db.migrating",
        "tcode.db.migrating-wal",
        "tcode.db.archive",
    ] {
        assert!(!root.join(leftover).exists(), "{leftover} left behind");
    }
}

#[test]
fn pinned_history_cuts_survive_mutation_and_close_releases_readers() {
    let dir = DataDir::new();
    let store = dir.store();
    let old = AgentEvent::SessionModel {
        model: "old".repeat(1000),
    };
    store
        .apply(&[Mutation::append_event("thread", 1, &old).unwrap()])
        .unwrap();
    let cut = store.snapshot_log("thread").unwrap();
    store
        .append_event(
            "thread",
            2,
            &AgentEvent::SessionModel {
                model: "appended".into(),
            },
        )
        .unwrap();
    assert_eq!(cut.end, 1);
    assert_eq!(
        cut.index,
        Some(TurnIndex {
            turns: 0,
            starts: vec![]
        })
    );
    let mut seen = Vec::new();
    cut.visit_projected_rows(
        0..u64::MAX,
        false,
        "fixture-preview",
        128,
        |r| {
            Cow::Owned(StoredEvent {
                event: AgentEvent::SessionModel {
                    model: "old-preview".into(),
                },
                ..r.clone()
            })
        },
        |row, r| {
            seen.push((row, r.event));
            true
        },
    )
    .unwrap();
    assert_eq!(
        seen,
        [(
            0,
            AgentEvent::SessionModel {
                model: "old-preview".into()
            }
        )]
    );
    let publication = cut.take_publication();
    let repl = b"{\"type\":\"session_model\",\"model\":\"replacement\"}\n".to_vec();
    store
        .apply(&[Mutation::replace_event_log("thread", repl)])
        .unwrap();
    publication.publish().unwrap();
    let current = store.snapshot_log("thread").unwrap();
    let mut seen = Vec::new();
    current
        .visit_projected_rows(
            0..current.end,
            false,
            "fixture-preview",
            128,
            |r| Cow::Borrowed(r),
            |_, r| {
                seen.push(r.event);
                true
            },
        )
        .unwrap();
    assert_eq!(
        seen,
        [AgentEvent::SessionModel {
            model: "replacement".into()
        }]
    );
    store.close().unwrap();
    assert!(
        current
            .visit_projected_rows(
                0..current.end,
                false,
                "fixture-preview",
                128,
                |r| Cow::Borrowed(r),
                |_, _| true
            )
            .is_err()
    );
}

#[test]
fn first_start_migrates_the_json_index_and_every_log_byte_for_byte() {
    let dir = DataDir::new();
    write_legacy_fixture(dir.path());
    let store = dir.store();
    assert!(store.needs_migration().unwrap());
    store.open().unwrap_err();
    assert_eq!(migrate(&store).unwrap(), Migration::Completed);
    assert!(!store.needs_migration().unwrap());
    store.open().unwrap();
    assert_fixture_migrated(&store, dir.path());

    store
        .append_event("mixed", 3000, &ev::turn_started("next"))
        .unwrap();
    let mut expected = MIXED_LOG.to_vec();
    expected.extend_from_slice(
        b"\n{\"ts\":3000,\"event\":{\"type\":\"turn_started\",\"turn_id\":\"next\"}}\n",
    );
    assert_eq!(store.read_event_log("mixed").unwrap(), expected);
    store.close().unwrap();
    assert!(store.read_file().is_err(), "a closed store serves nothing");

    write_files(
        dir.path(),
        &[("sessions.json", b"[]"), ("mixed.jsonl", b"")],
    );
    let reopened = dir.store();
    assert!(!reopened.needs_migration().unwrap());
    assert_eq!(reopened.read_event_log("mixed").unwrap(), expected);
    assert_eq!(reopened.read_file().unwrap().sessions.len(), 2);
    assert_eq!(fs::read(dir.path().join("sessions.json")).unwrap(), b"[]");
}

#[test]
fn legacy_bare_array_index_migrates_with_one_derived_project_per_root() {
    let dir = DataDir::new();
    let legacy = serde_json::json!([
        {"id": "s1", "title": "One", "provider": "claude_code", "cwd": "/work/alpha", "created_at": 1, "updated_at": 10},
        {"id": "s2", "title": "Two", "provider": "codex", "cwd": "/work/alpha", "created_at": 2, "updated_at": 20},
        {"id": "s3", "title": "Three", "provider": "codex", "cwd": "/work/beta", "created_at": 3, "updated_at": 30}
    ]);
    fs::write(dir.path().join("sessions.json"), legacy.to_string()).unwrap();

    let file = dir.migrated().read_file().unwrap();
    assert_eq!(file.projects.len(), 2);
    let alpha = file
        .projects
        .iter()
        .find(|p| p.root == Path::new("/work/alpha"))
        .unwrap();
    assert_eq!(alpha.name, "alpha");
    let proj_of = |id: &str| {
        file.sessions
            .iter()
            .find(|s| s.id == id)
            .unwrap()
            .project_id
            .as_deref()
    };
    assert_eq!(proj_of("s1"), Some(alpha.id.as_str()));
    assert_eq!(proj_of("s2"), proj_of("s1"));
    assert_ne!(proj_of("s3"), proj_of("s1"));
    let ids: Vec<_> = dir
        .store()
        .load_index()
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["s3", "s2", "s1"]);
}

#[test]
fn an_unparseable_index_stops_the_migration_and_changes_nothing() {
    let dir = DataDir::new();
    write_files(
        dir.path(),
        &[
            ("sessions.json", b"not valid session json"),
            ("orphan.jsonl", ORPHAN_LOG),
        ],
    );
    let store = dir.store();
    let mut before = snapshot(dir.path());

    let error = migrate(&store).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
    let mut after = snapshot(dir.path());
    before.remove(LOCK_FILE);
    after.remove(LOCK_FILE);
    assert_eq!(after, before);
}

fn archive_list(names: &[&str]) -> Vec<u8> {
    serde_json::to_vec(names).unwrap()
}

#[test]
fn a_start_after_an_interrupted_migration_discards_the_staging_files_and_starts_over() {
    let dir = DataDir::new();
    write_legacy_fixture(dir.path());
    write_files(
        dir.path(),
        &[
            ("tcode.db.migrating", b"partial"),
            ("tcode.db.migrating-wal", b"torn frames"),
        ],
    );
    let store = dir.migrated();
    assert_fixture_migrated(&store, dir.path());
    store.close().unwrap();

    fs::rename(
        dir.path().join(DB_FILE),
        dir.path().join("tcode.db.migrating"),
    )
    .unwrap();
    write_legacy_fixture(dir.path());
    fs::write(
        dir.path().join("tcode.db.archive"),
        archive_list(&LEGACY_FILES),
    )
    .unwrap();
    assert_fixture_migrated(&dir.migrated(), dir.path());
}

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fs::read_dir(root)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            let bytes = if entry.file_type().unwrap().is_dir() {
                b"<dir>".to_vec()
            } else if name == LOCK_FILE || name.starts_with(DB_FILE) {
                b"<store file>".to_vec()
            } else {
                fs::read(entry.path()).unwrap()
            };
            (name, bytes)
        })
        .collect()
}

#[test]
fn a_cancelled_migration_changes_no_source_and_the_next_one_completes() {
    let dir = DataDir::new();
    write_legacy_fixture(dir.path());
    let bulk_line = format!(
        "{{\"ts\":1,\"event\":{{\"type\":\"turn_started\",\"turn_id\":\"{}\"}}}}\n",
        "x".repeat(4000)
    );
    let bulk = bulk_line.repeat(migrate::CHUNK_BYTES / bulk_line.len() + 1);
    assert!(bulk.len() > migrate::CHUNK_BYTES);
    fs::write(dir.path().join("bulk.jsonl"), &bulk).unwrap();
    let store = dir.store();
    assert!(store.needs_migration().unwrap());
    let mut sources = snapshot(dir.path());
    sources.remove(LOCK_FILE);

    type Stop = fn(&MigrationProgress) -> bool;
    let stops: [(&str, Stop); 3] = [
        ("scanning", |p| p.phase == MigrationPhase::Scanning),
        ("inside a log", |p| {
            p.phase == MigrationPhase::Importing && p.bytes_done > 0 && p.threads_done == 0
        }),
        ("between logs", |p| {
            p.phase == MigrationPhase::Importing && p.threads_done == 2
        }),
    ];
    for (point, stop) in stops {
        let cancel = AtomicBool::new(false);
        let mut seen = None;
        let outcome = store
            .migrate(
                |p| {
                    if !cancel.load(Ordering::Relaxed) && stop(&p) {
                        seen = Some(p);
                        cancel.store(true, Ordering::Relaxed);
                    }
                },
                &cancel,
            )
            .unwrap();
        assert_eq!(outcome, Migration::Cancelled, "{point}");
        assert!(seen.is_some(), "{point}: never reached");
        let mut after = snapshot(dir.path());
        assert!(after.remove(LOCK_FILE).is_some());
        assert_eq!(after, sources, "{point}");
        assert!(store.needs_migration().unwrap(), "{point}");
    }

    let mut reports = Vec::new();
    let outcome = store
        .migrate(|p| reports.push(p), &AtomicBool::new(false))
        .unwrap();
    assert_eq!(outcome, Migration::Completed);
    let mut phases: Vec<_> = reports.iter().map(|p| p.phase).collect();
    phases.dedup();
    assert_eq!(
        phases,
        [
            MigrationPhase::Scanning,
            MigrationPhase::Importing,
            MigrationPhase::Publishing,
            MigrationPhase::Archiving
        ]
    );
    let log_bytes = (MIXED_LOG.len() + ORPHAN_LOG.len() + bulk.len()) as u64;
    let imp = reports
        .iter()
        .rfind(|p| p.phase == MigrationPhase::Importing)
        .unwrap();
    assert_eq!(
        (
            imp.threads_done,
            imp.threads_total,
            imp.bytes_done,
            imp.bytes_total
        ),
        (4, 4, log_bytes, log_bytes)
    );
    let last = reports.last().unwrap();
    assert_eq!(
        (last.threads_done, last.bytes_done),
        (last.threads_total, last.bytes_total)
    );
    assert_eq!(store.read_event_log("bulk").unwrap(), bulk.as_bytes());
    assert_fixture_migrated(&store, dir.path());
}

#[test]
fn a_start_after_an_interrupted_archival_finishes_it_and_loses_no_source() {
    let dir = DataDir::new();
    write_legacy_fixture(dir.path());
    dir.migrated().close().unwrap();

    fs::rename(
        dir.path().join("legacy/mixed.jsonl"),
        dir.path().join("mixed.jsonl"),
    )
    .unwrap();
    fs::copy(
        dir.path().join("legacy/orphan.jsonl"),
        dir.path().join("orphan.jsonl"),
    )
    .unwrap();
    write_files(
        dir.path(),
        &[
            ("legacy/orphan.jsonl", b"older copy"),
            ("tcode.db.archive", &archive_list(&LEGACY_FILES)),
        ],
    );

    let store = dir.store();
    store.open().unwrap();
    assert!(
        !dir.path().join("tcode.db.archive").exists() && !dir.path().join("mixed.jsonl").exists()
    );
    assert_eq!(
        fs::read(dir.path().join("orphan.jsonl")).unwrap(),
        ORPHAN_LOG
    );
    assert!(!dir.path().join(LEGACY_DIR_NAME).exists());
    assert_eq!(store.read_event_log("mixed").unwrap(), MIXED_LOG);
}

#[test]
fn an_unfinished_newer_or_corrupt_database_is_refused_and_left_untouched() {
    let set_version = |root: &Path, version: i64| {
        let db = db::Db::open(&root.join(DB_FILE), None).unwrap();
        db.write(|db, c| {
            db.execute(c, &format!("PRAGMA user_version = {version}"), ())
                .map(drop)
        })
        .unwrap();
        db.checkpoint().unwrap();
    };
    for (version, expected) in [(0, "never completed"), (2, "newer Tcode")] {
        let dir = DataDir::new();
        dir.store()
            .upsert_meta(&SessionMeta::new(ProviderKind::Codex, "/w".into(), None))
            .unwrap();
        dir.store().close().unwrap();
        set_version(dir.path(), version);
        write_files(dir.path(), &[("legacy/mixed.jsonl", MIXED_LOG)]);
        let before = fs::read(dir.path().join(DB_FILE)).unwrap();
        let error = dir.store().open().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains(expected), "{error}");
        assert_eq!(fs::read(dir.path().join(DB_FILE)).unwrap(), before);
        assert_eq!(
            fs::read(dir.path().join("legacy/mixed.jsonl")).unwrap(),
            MIXED_LOG
        );
    }

    let dir = DataDir::new();
    let garbage = vec![0x5a_u8; 8192];
    fs::write(dir.path().join(DB_FILE), &garbage).unwrap();
    let error = dir.store().open().unwrap_err();
    assert!(error.to_string().contains(DB_FILE), "{error}");
    assert_eq!(fs::read(dir.path().join(DB_FILE)).unwrap(), garbage);
}

#[test]
fn session_index_upserts_orders_and_removes_only_the_selected_session() {
    let dir = DataDir::new();
    let store = dir.store();
    let mut a = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/a"), None);
    a.updated_at = 100;
    let mut b = SessionMeta::new(ProviderKind::ClaudeCode, PathBuf::from("/b"), None);
    b.updated_at = 200;
    store.upsert_meta(&a).unwrap();
    store.upsert_meta(&b).unwrap();

    let index = store.load_index().unwrap();
    assert_eq!(
        (index.len(), index[0].id.as_str(), index[1].id.as_str()),
        (2, b.id.as_str(), a.id.as_str())
    );

    let mut a2 = a.clone();
    a2.title = "renamed".into();
    store.upsert_meta(&a2).unwrap();
    let index = store.load_index().unwrap();
    assert_eq!(
        (
            index.len(),
            index.iter().find(|m| m.id == a.id).unwrap().title.as_str()
        ),
        (2, "renamed")
    );
    for (meta, ts) in [(&a, 1), (&b, 2)] {
        store
            .append_event(&meta.id, ts, &ev::turn_started(&format!("turn-{ts}")))
            .unwrap();
    }
    store.remove_session(&a.id).unwrap();
    store.remove_session(&a.id).unwrap();
    let remaining = store.load_index().unwrap();
    assert_eq!(
        (remaining.len(), remaining[0].id.as_str()),
        (1, b.id.as_str())
    );
    assert!(store.read_event_log(&a.id).unwrap().is_empty());
    assert_eq!(
        store.read_event_log(&b.id).unwrap(),
        b"{\"ts\":2,\"event\":{\"type\":\"turn_started\",\"turn_id\":\"turn-2\"}}\n"
    );
}

#[test]
fn a_cloned_or_imported_log_keeps_its_exact_bytes() {
    let dir = DataDir::new();
    let store = dir.store();
    let authored = b"{\"ts\":3000,\"author\":{\"device_id\":\"phone\",\"name\":\"Alice\"},\"event\":{\"type\":\"turn_started\",\"turn_id\":\"shared\"}}\n";
    let mut log = MIXED_LOG.to_vec();
    log.push(b'\n');
    log.extend_from_slice(authored);
    let fork = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/w"), None);
    store
        .apply(&[
            Mutation::replace_event_log("source", log.clone()),
            Mutation::clone_events("source", &fork.id),
            Mutation::upsert_meta(fork.clone()),
            Mutation::clone_events("missing", "empty-fork"),
        ])
        .unwrap();
    assert_eq!(
        (
            store.read_event_log("source").unwrap(),
            store.read_event_log(&fork.id).unwrap()
        ),
        (log.clone(), log)
    );
    let records = store.read_events(&fork.id).unwrap();
    assert_eq!(
        records.last().unwrap().author,
        Some(Author {
            device_id: "phone".into(),
            name: "Alice".into()
        })
    );
    assert!(
        records[..records.len() - 1]
            .iter()
            .all(|r| r.author.is_none())
    );
    assert!(store.read_event_log("empty-fork").unwrap().is_empty());
    assert_eq!(store.load_index().unwrap(), [fork]);
}

#[test]
fn removing_project_cleans_only_managed_icons() {
    let dir = DataDir::new();
    let root = dir.path();
    let store = dir.store();
    fs::create_dir(root.join("project-icons")).unwrap();
    let mut project = Project::from_root(root.join("project"));
    for (path, managed) in [
        (root.join("project-icons/icon.png"), true),
        (root.join("original.png"), false),
    ] {
        fs::write(&path, b"stored image").unwrap();
        project.icon_path = Some(path.clone());
        store.upsert_project(&project).unwrap();
        assert_eq!(
            store.read_file().unwrap().projects[0].icon_path.as_ref(),
            Some(&path)
        );
        store.remove_project(&project.id).unwrap();
        assert!(store.read_file().unwrap().projects.is_empty());
        assert_eq!(path.exists(), !managed);
    }
}

#[test]
fn command_cache_is_kept_per_native_home_and_acp_agent() {
    let dir = DataDir::new();
    let store = dir.store();
    let native = vec![ProviderCommand {
        name: "review".into(),
        description: Some("Review the current changes".into()),
        kind: ProviderCommandKind::Command,
        inline: true,
    }];
    let acp = vec![ProviderCommand {
        name: "browser".into(),
        description: None,
        kind: ProviderCommandKind::Skill,
        inline: false,
    }];
    let default_home = CommandsCacheKey::Native {
        provider: ProviderKind::ClaudeCode,
        home: None,
    };
    let shadow_home = CommandsCacheKey::Native {
        provider: ProviderKind::ClaudeCode,
        home: Some(PathBuf::from("/tmp/claude-shadow")),
    };
    let agent = CommandsCacheKey::Acp {
        agent_id: "vendor/agent".into(),
    };
    std::fs::write(
        store.commands_path(&default_home),
        r#"[{"name":"review","description":"Review the current changes","kind":"command"}]"#,
    )
    .unwrap();
    let old = store.load_commands(&default_home);
    assert_eq!(old[0].name, "review");
    assert!(!old[0].inline);
    store.save_commands(&default_home, &native).unwrap();
    store.save_commands(&agent, &acp).unwrap();

    let reopened = SessionStore::open_at(dir.path().to_path_buf()).unwrap();
    assert_eq!(reopened.load_commands(&default_home), native);
    assert!(reopened.load_commands(&shadow_home).is_empty());
    assert_eq!(reopened.load_commands(&agent), acp);
    assert!(
        reopened
            .load_commands(&CommandsCacheKey::Acp {
                agent_id: "different-agent".into()
            })
            .is_empty()
    );

    reopened.save_commands(&shadow_home, &native).unwrap();
    reopened.invalidate_commands(&default_home).unwrap();
    reopened.invalidate_commands(&default_home).unwrap();
    assert!(reopened.load_commands(&default_home).is_empty());
    assert_eq!(reopened.load_commands(&shadow_home), native);
}

struct Child {
    process: std::process::Child,
    stdout: BufReader<std::process::ChildStdout>,
    phases: Vec<String>,
    report: String,
}

impl Child {
    fn spawn(root: &Path, previous: Option<&Path>) -> std::process::Child {
        let mut command = crate::process::command(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "store::tests::store_owner_process",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("TCODE_DATA_DIR", root)
            .env_remove("LEGACY_TCODE_DATA_DIR");
        if let Some(prev) = previous {
            command.env("LEGACY_TCODE_DATA_DIR", prev);
        }
        command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }

    fn report(mut process: std::process::Child) -> Self {
        let mut stdout = BufReader::new(process.stdout.take().unwrap());
        let (mut line, mut phases) = (String::new(), Vec::new());
        let report = loop {
            line.clear();
            assert!(
                stdout.read_line(&mut line).unwrap() > 0,
                "the child exited without reporting"
            );
            if let Some((_, phase)) = line.trim_end().split_once(OWNER_PHASE) {
                phases.push(phase.to_owned());
            }
            if let Some((_, report)) = line.trim_end().split_once(OWNER_REPORT) {
                break report.to_owned();
            }
        };
        Self {
            process,
            stdout,
            phases,
            report,
        }
    }

    fn release(mut self) {
        drop(self.process.stdin.take());
        std::io::copy(&mut self.stdout, &mut std::io::sink()).unwrap();
        assert!(self.process.wait().unwrap().success());
    }
}

const OWNER_REPORT: &str = "store owner: ";
const OWNER_PHASE: &str = "store owner phase: ";

#[test]
#[ignore = "the other process of the ownership tests below, which run it"]
fn store_owner_process() {
    let store = SessionStore::open_host(None).unwrap();
    let opened = store.needs_migration().and_then(|needed| {
        if needed {
            let mut last = None;
            let outcome = store.migrate(
                |p| {
                    if last != Some(p.phase) {
                        println!("{OWNER_PHASE}{:?}", p.phase);
                        last = Some(p.phase);
                    }
                },
                &AtomicBool::new(false),
            )?;
            assert_eq!(outcome, Migration::Completed);
        }
        store.open()
    });
    match opened {
        Ok(()) => println!("{OWNER_REPORT}OPEN"),
        Err(error) => println!("{OWNER_REPORT}ERR {:?} {error}", error.kind()),
    }
    std::io::stdout().flush().unwrap();
    let _ = std::io::stdin().read(&mut [0_u8; 1]);
    store.close().unwrap();
}

#[test]
fn a_second_process_is_refused_and_a_relaunch_waits_for_the_owner_to_exit() {
    let dir = DataDir::new();
    let owner = Child::report(Child::spawn(dir.path(), None));
    assert_eq!(owner.report, "OPEN");

    let error = dir.store().open().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::ResourceBusy);
    assert!(
        error
            .to_string()
            .contains(&dir.path().display().to_string()),
        "{error}"
    );

    crate::relaunch::write(
        dir.path(),
        &crate::relaunch::RelaunchMarker {
            reopen_settings: "computer_use".into(),
            active_session: None,
        },
    )
    .unwrap();
    let waiting = std::thread::spawn({
        let store = dir.store();
        move || store.open()
    });
    owner.release();
    waiting.join().unwrap().unwrap();
    assert!(crate::relaunch::pending(dir.path()));
}

#[test]
fn two_simultaneous_first_launches_migrate_once() {
    let dir = DataDir::new();
    write_legacy_fixture(dir.path());
    let (first, second) = (
        Child::report(Child::spawn(dir.path(), None)),
        Child::report(Child::spawn(dir.path(), None)),
    );
    let mut reports = [first.report.clone(), second.report.clone()];
    reports.sort();
    assert_eq!(reports[1], "OPEN", "{reports:?}");
    assert!(reports[0].starts_with("ERR ResourceBusy"), "{reports:?}");
    first.release();
    second.release();
    assert_fixture_migrated(&dir.store(), dir.path());
}

pub(super) fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let kind = fs::symlink_metadata(&path).unwrap().file_type();
            let rel = path.strip_prefix(root).unwrap().to_owned();
            if kind.is_symlink() {
                out.insert(
                    rel,
                    fs::read_link(&path)
                        .unwrap()
                        .to_string_lossy()
                        .as_bytes()
                        .to_vec(),
                );
            } else if kind.is_dir() {
                out.insert(rel, b"<dir>".to_vec());
                walk(root, &path, out);
            } else {
                out.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

pub(super) fn write_older_data_dir(previous: &Path) {
    write_files(
        previous,
        &[
            ("settings.json", br#"{"locale":"en"}"#),
            ("traverse.json", br#"{"key":"machine"}"#),
            ("attachments/session-1/a.png", &[0x89, b'P', b'N', b'G']),
            ("project-icons/p1.png", b"icon"),
            ("profile-homes/claude/.claude/settings.json", b"{}"),
            ("legacy/older.jsonl", ORPHAN_LOG),
            (".DS_Store", b"finder"),
        ],
    );
}

#[test]
fn a_start_moves_an_older_data_dir_in_then_migrates_it_and_leaves_nothing_behind() {
    let home = DataDir::new();
    let (previous, root) = (
        home.path().join("Application Support/tcode"),
        home.path().join(".tcode"),
    );
    write_older_data_dir(&previous);
    write_legacy_fixture(&previous);
    write_files(&root, &[("worktrees/thread-1/README", b"checkout")]);
    let mut expected = tree(&previous);
    expected.retain(|p, _| {
        !p.starts_with("legacy")
            && p != Path::new(".DS_Store")
            && !LEGACY_FILES.iter().any(|n| p == Path::new(n))
    });
    expected.extend(tree(&root));

    let owner = Child::report(Child::spawn(&root, Some(&previous)));
    assert_eq!(owner.report, "OPEN");
    assert_eq!(
        owner.phases,
        [
            MigrationPhase::Relocating,
            MigrationPhase::Scanning,
            MigrationPhase::Importing,
            MigrationPhase::Publishing,
            MigrationPhase::Archiving
        ]
        .map(|p| format!("{p:?}"))
    );
    owner.release();

    assert!(!previous.exists(), "the older data dir is left behind");
    let mut after = tree(&root);
    after.retain(|p, _| p != Path::new(LOCK_FILE) && !p.to_string_lossy().starts_with(DB_FILE));
    assert_eq!(after, expected);
    assert_fixture_migrated(&SessionStore::open_at(root.clone()).unwrap(), &root);
}

const SNAPSHOT_LOG: &[u8] = b"{\"ts\":1,\"event\":{\"type\":\"turn_started\",\"turn_id\":\"t1\"}}\n\
{\"type\":\"turn_changes_updated\",\"turn_id\":\"t1\",\"changes\":[{\"path\":\"f\",\"kind\":\"modify\",\"diff\":\"-a\\n+b\\n\"}],\"completeness\":\"exact\"}\n\
\n\
{\"ts\":3,\"event\":{\"type\":\"turn_changes_updated\",\"turn_id\":\"t1\",\"changes\":[{\"path\":\"f\",\"kind\":\"modify\",\"diff\":\"-a\\n+c\\n\"}],\"completeness\":\"exact\"}}\n\
{\"ts\":4,\"event\":{\"type\":\"turn_completed\",\"turn_id\":\"t1\",\"status\":\"completed\",\"usage\":null}}\n\
{\"ts\":5,\"event\":{\"type\":\"turn_started\",\"turn_id\":\"t2\"}}\n\
{\"author\":{\"device_id\":\"phone\",\"name\":\"Alice\"},\"ts\":6,\"event\":{\"type\":\"turn_changes_updated\",\"turn_id\":\"t2\",\"changes\":[{\"path\":\"g\",\"kind\":\"create\",\"diff\":\"+d\\n\"}],\"completeness\":\"exact\"}}\n\
{\"ts\":7,\"event\":{\"type\":\"turn_changes_updated\",\"turn_id\":\"t2\",\"changes\":[{\"path\":\"g\",\"kind\":\"create\",\"diff\":\"+e\\n\"}],\"completeness\":\"exact\"}}\n";

fn compact(store: &SessionStore, id: &str) -> Compaction {
    let mut plan = store.plan_compaction(id).unwrap();
    loop {
        if let Some(outcome) = store.compact(&mut plan).unwrap() {
            return outcome;
        }
    }
}

fn rows(store: &SessionStore, id: &str) -> Vec<Vec<u8>> {
    store
        .read_event_log(id)
        .unwrap()
        .split_inclusive(|b| *b == b'\n')
        .map(<[u8]>::to_vec)
        .collect()
}

#[test]
fn superseded_snapshots_lose_their_diffs_in_place_once() {
    let dir = DataDir::new();
    let mut store = dir.store();
    store
        .apply(&[
            Mutation::upsert_meta(meta_at("codex", "/w")),
            Mutation::replace_event_log("codex", SNAPSHOT_LOG.to_vec()),
            Mutation::replace_event_log("orphan", SNAPSHOT_LOG.to_vec()),
        ])
        .unwrap();
    let before = rows(&store, "codex");
    let folded = tcode_core::session::Timeline::fold_events(store.read_events("codex").unwrap());
    assert_eq!(store.threads_to_compact().unwrap(), ["codex"]);

    let Compaction::Compacted { rewritten, .. } = compact(&store, "codex") else {
        panic!("superseded snapshots lose their diffs")
    };
    assert_eq!(rewritten, 2);
    let mut expected = before;
    expected[1] = b"{\"type\":\"turn_changes_updated\",\"turn_id\":\"t1\",\"changes\":[{\"path\":\"f\",\"kind\":\"modify\",\"diff\":null}],\"completeness\":\"exact\"}\n".to_vec();
    expected[6] = b"{\"author\":{\"device_id\":\"phone\",\"name\":\"Alice\"},\"ts\":6,\"event\":{\"type\":\"turn_changes_updated\",\"turn_id\":\"t2\",\"changes\":[{\"path\":\"g\",\"kind\":\"create\",\"diff\":null}],\"completeness\":\"exact\"}}\n".to_vec();
    assert_eq!(rows(&store, "codex"), expected);
    assert_eq!(
        tcode_core::session::Timeline::fold_events(store.read_events("codex").unwrap()),
        folded
    );
    assert!(store.threads_to_compact().unwrap().is_empty());
    assert_eq!(compact(&store, "codex"), Compaction::Unchanged);

    store.close().unwrap();
    store = dir.store();
    assert!(store.threads_to_compact().unwrap().is_empty());
    store.backfill_thread_activity(&["codex".into()]).unwrap();
    let last_line = std::str::from_utf8(
        SNAPSHOT_LOG
            .split_inclusive(|b| *b == b'\n')
            .next_back()
            .unwrap(),
    )
    .unwrap();
    store
        .append_event("codex", 8, &parse_stored_line(last_line).unwrap().event)
        .unwrap();
    let snapshots: Vec<_> = store
        .read_events("codex")
        .unwrap()
        .into_iter()
        .filter_map(|r| match r.event {
            AgentEvent::TurnChangesUpdated { changes, .. } => Some(changes[0].diff.is_some()),
            _ => None,
        })
        .collect();
    assert_eq!(snapshots, [false, true, false, false, true]);
    assert!(store.threads_to_compact().unwrap().is_empty());
    store.upsert_meta(&meta_at("fresh", "/w")).unwrap();
    store
        .append_event("fresh", 1, &ev::turn_started("fresh"))
        .unwrap();
    assert!(store.threads_to_compact().unwrap().is_empty());
    store
        .apply(&[Mutation::replace_event_log("codex", SNAPSHOT_LOG.to_vec())])
        .unwrap();
    assert_eq!(store.threads_to_compact().unwrap(), ["codex"]);
}

#[test]
fn a_thread_with_an_undecodable_row_keeps_every_row() {
    let dir = DataDir::new();
    let store = dir.store();
    store.upsert_meta(&meta_at("codex", "/w")).unwrap();
    for (label, bad) in [
        ("unparseable", &b"{not valid json}\n"[..]),
        ("not UTF-8", &b"\xff\xfe{}\n"[..]),
    ] {
        let mut log = SNAPSHOT_LOG.to_vec();
        let at: usize = SNAPSHOT_LOG
            .split_inclusive(|b| *b == b'\n')
            .take(5)
            .map(<[u8]>::len)
            .sum();
        log.splice(at..at, bad.iter().copied());
        store
            .apply(&[Mutation::replace_event_log("codex", log.clone())])
            .unwrap();
        assert_eq!(store.threads_to_compact().unwrap(), ["codex"]);
        assert_eq!(
            compact(&store, "codex"),
            Compaction::Undecodable { position: 5 },
            "{label}"
        );
        assert_eq!(store.read_event_log("codex").unwrap(), log, "{label}");
        assert!(store.threads_to_compact().unwrap().is_empty(), "{label}");
    }
}

#[test]
fn appended_turn_boundaries_match_replay_across_restarts_imports_and_forks() {
    use tcode_core::session::Timeline;
    const LOG: &str = include_str!("fixtures/turn-index.jsonl");
    let dir = DataDir::new();
    let mut store = dir.store();
    let (mut fold, mut starts) = (
        Timeline::default(),
        tcode_core::session::TurnStarts::default(),
    );
    for (row, line) in LOG.lines().enumerate() {
        let record = parse_stored_line(line).unwrap();
        starts.apply(&fold.apply_stored(&record), row as u64);
        store
            .append_event("thread", row as u64, &record.event)
            .unwrap();
        assert_eq!(
            store.turn_index("thread").unwrap(),
            Some(TurnIndex {
                turns: fold.turns.len() as u64,
                starts: starts.rows().to_vec()
            }),
            "row {row}"
        );
        if row == 9 {
            store.close().unwrap();
            store = dir.store();
        }
    }
    let expected = TurnIndex {
        turns: 2,
        starts: vec![60, 68],
    };
    assert_eq!(store.turn_index("thread").unwrap(), Some(expected.clone()));
    store
        .apply(&[
            Mutation::replace_event_log("import", LOG.as_bytes().to_vec()),
            Mutation::clone_events("thread", "fork"),
        ])
        .unwrap();
    assert!(store.turn_index("import").unwrap().is_none());
    store.upsert_meta(&meta_at("import", dir.path())).unwrap();
    store.backfill_thread_activity(&["import".into()]).unwrap();
    for id in ["import", "fork"] {
        assert_eq!(store.turn_index(id).unwrap(), Some(expected.clone()));
    }
    store
        .apply(&[
            Mutation::clone_events_to("thread", "before", CloneBound::BeforeTurn(1)),
            Mutation::clone_events_to("thread", "through", CloneBound::ThroughTurnOpening(1)),
        ])
        .unwrap();
    let source = rows(&store, "thread");
    for (id, end, starts) in [("before", 68, vec![60, 64]), ("through", 69, vec![60, 68])] {
        assert_eq!(rows(&store, id), source[..end], "{id}");
        assert_eq!(
            store.turn_index(id).unwrap(),
            Some(TurnIndex {
                turns: starts.len() as u64,
                starts
            }),
            "{id}: its own index"
        );
    }
    store
        .run("seed an older fold version", |st| {
            st.write(|st, c| st.execute(c, "UPDATE turn_index SET fold_version = 0 WHERE thread = (SELECT key FROM threads WHERE id = 'thread')", ()).map(drop))
        })
        .unwrap();
    assert!(store.turn_index("thread").unwrap().is_none());
    store.upsert_meta(&meta_at("thread", dir.path())).unwrap();
    store.backfill_thread_activity(&["thread".into()]).unwrap();
    assert_eq!(store.turn_index("thread").unwrap(), Some(expected));
    store.remove_session("thread").unwrap();
    assert!(store.turn_index("thread").unwrap().is_none());
}

#[test]
fn item_rows_recorded_before_canonical_items_are_read() {
    use std::collections::HashSet;
    let legacy = [
        include_str!("fixtures/legacy-tool-output.jsonl"),
        include_str!("fixtures/legacy-codex-items.jsonl"),
        "{\"ts\":1,\"event\":{\"type\":\"item_completed\",\"id\":\"add\",\"content\":{\"kind\":\"file_change\",\"status\":\"completed\",\"changes\":[{\"path\":\"a.md\",\"kind\":\"create\",\"diff\":\"- list\\n\"}]}}}\n",
        "{\"ts\":1,\"event\":{\"type\":\"item_completed\",\"id\":\"call_37_0\",\"content\":{\"kind\":\"tool_call\",\"name\":\"tcode_probe__echo_upper\",\"input\":{\"tool_name\":\"tcode_probe__echo_upper\",\"tool_input\":{\"text\":\"hello mcp\"}},\"output\":\"HELLO MCP\",\"status\":\"completed\"}}}\n",
    ]
    .concat();
    let dir = DataDir::new();
    let store = dir.store();
    let meta = meta_at("legacy", "/w");
    store
        .apply(&[
            Mutation::upsert_meta(meta.clone()),
            Mutation::replace_event_log("legacy", legacy.clone().into_bytes()),
        ])
        .unwrap();
    let ids: Vec<String> = legacy
        .lines()
        .map(|l| {
            serde_json::from_str::<serde_json::Value>(l).unwrap()["event"]["id"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();

    let log = store.read_log("legacy").unwrap();
    let read: Vec<&str> = log
        .records
        .iter()
        .map(|r| match &r.event {
            AgentEvent::ItemCompleted(item) => item.id.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(read, ids);
    let distinct: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let timeline = tcode_core::session::Timeline::fold_stored(&log.records);
    let shown: HashSet<&str> = timeline.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(shown, distinct);
    let searched = crate::session_search::extract_searchable_entries(&log);
    assert_eq!(
        searched
            .iter()
            .map(|e| e.entry_id.as_str())
            .collect::<HashSet<_>>(),
        distinct
    );

    crate::export::render_thread(&store, &meta, tcode_protocol::ThreadExportFormat::Markdown)
        .unwrap();
    crate::export::render_thread(&store, &meta, tcode_protocol::ThreadExportFormat::Jsonl).unwrap();
}

#[test]
fn an_agent_of_a_workflow_run_reads_back_on_its_run() {
    let dir = DataDir::new();
    let store = dir.store();
    for event in [
        ev::started(item::workflow_run("run", &[], ItemStatus::InProgress)),
        ev::started(item::run_agent(
            "run",
            1,
            "top",
            ItemStatus::InProgress,
            agent::RunPlace::default(),
        )),
    ] {
        store.append_event("lead", 1, &event).unwrap();
    }
    let timeline = tcode_core::session::Timeline::fold_events(store.read_events("lead").unwrap());
    assert_eq!(timeline.entries.len(), 1);
    let agents: Vec<_> = timeline.subagents().map(|a| (a.run, a.id)).collect();
    assert_eq!(agents, [(Some("run"), "run:1")]);
}

#[test]
fn a_workflow_run_recorded_as_a_nested_thread_still_reads() {
    let lead = r#"{"ts":1,"event":{"type":"item_started","id":"run","content":{"kind":"tool_call","name":"Workflow","input":{"script":"agent('Dust')"},"output":null,"status":"in_progress"}}}
{"ts":2,"event":{"type":"item_updated","id":"run","content":{"kind":"subagent","agent_type":"sweep","description":"Sweep the shelves","status":"in_progress","summary":null}}}
{"ts":9,"event":{"type":"item_updated","id":"run","content":{"kind":"subagent","agent_type":"sweep","description":"Sweep the shelves","status":"completed","summary":"Swept"}}}
"#;
    let mirror = r#"{"ts":2,"event":{"type":"item_started","id":"run:call","content":{"kind":"tool_call","name":"Workflow","input":{"script":"agent('Dust')"},"output":null,"status":"in_progress"}}}
{"ts":3,"event":{"type":"item_started","id":"run:1","content":{"kind":"subagent","agent_type":"Dust","description":"top","status":"in_progress","summary":null,"model":"opus"}}}
{"ts":8,"event":{"type":"item_updated","id":"run:1","content":{"kind":"subagent","agent_type":"Dust","description":"top","status":"completed","summary":"Clean","model":"opus"}}}
"#;
    let dir = DataDir::new();
    let store = dir.store();
    let read = |id: &str, log: &str| {
        store
            .apply(&[Mutation::replace_event_log(id, log.as_bytes().to_vec())])
            .unwrap();
        tcode_core::session::Timeline::fold_events(store.read_events(id).unwrap())
    };
    let subagent = |timeline: &tcode_core::session::Timeline| match timeline.subagents().next() {
        Some(tcode_core::session::TimelineSubagent {
            id,
            run: None,
            content:
                ItemContent::Subagent {
                    agent_type,
                    status: ItemStatus::Completed,
                    summary: Some(summary),
                    ..
                },
            ..
        }) => [id, agent_type, summary].map(str::to_owned),
        other => panic!("{other:?}"),
    };
    let lead = read("lead", lead);
    assert_eq!(lead.entries.len(), 1);
    assert_eq!(subagent(&lead), ["run", "sweep", "Swept"]);
    let mirror = read("mirror", mirror);
    let shown: Vec<_> = mirror.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(shown, ["run:call", "run:1"]);
    assert_eq!(subagent(&mirror), ["run:1", "Dust", "Clean"]);
}

fn decoded_rows(store: &SessionStore, id: &str) -> (Vec<(u64, Vec<u8>)>, usize) {
    store
        .run("read rows", |st| {
            st.read(|st, conn| {
                let mut out = (Vec::new(), 0);
                let Some(thread) = rows::thread(st, conn, id)? else {
                    return Ok(out);
                };
                let codec = st.codec();
                let mut decoder = codec.decoder();
                rows::visit(st, conn, &thread, 0..u64::MAX, false, |pos, row| {
                    let decoded = st.decode(&mut decoder, &row, Mode::Full)?;
                    out.1 += usize::from(decoded.missing);
                    out.0.push((pos, decoded.bytes));
                    Ok(true)
                })?;
                Ok(out)
            })
        })
        .unwrap()
}

fn fold_rows<'a>(rows: impl IntoIterator<Item = &'a [u8]>) -> tcode_core::session::Timeline {
    let mut fold = tcode_core::session::Timeline::default();
    for line in rows {
        if let Ok(Some(record)) = decode_row(line) {
            fold.apply_stored(&record);
        }
    }
    fold
}

fn image_bytes(seed: u32, len: usize) -> Vec<u8> {
    let mut state = seed.wrapping_mul(2_654_435_761) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect()
}

fn images_log() -> Vec<u8> {
    use base64::Engine as _;
    let mut log = include_str!("fixtures/legacy-images.jsonl").to_owned();
    let specs = [
        ("A", 10_000),
        ("B", 38_000),
        ("C", 30_000),
        ("D", 21_000),
        ("E", 5_000),
        ("F", 3_100),
        ("G", 600),
    ];
    for (i, (name, len)) in specs.into_iter().enumerate() {
        let run = base64::engine::general_purpose::STANDARD.encode(image_bytes(i as u32, len));
        log = log.replace(&format!("@{name}@"), &run);
    }
    log.replace("@H@", &"A".repeat(5_001)).into_bytes()
}

fn stream_log(turns: usize) -> Vec<u8> {
    let (mut log, mut ts) = (String::new(), 1);
    let mut line = |event: String| {
        ts += 1;
        log.push_str(&format!("{{\"ts\":{ts},\"event\":{event}}}\n"));
    };
    for turn in 0..turns {
        line(format!(
            "{{\"type\":\"turn_started\",\"turn_id\":\"t{turn}\"}}"
        ));
        for text in ["Hel", "lo ", "world"] {
            line(format!(
                "{{\"type\":\"delta\",\"item_id\":\"a{turn}\",\"kind\":\"assistant_text\",\"text\":\"{text}\"}}"
            ));
        }
        line(format!(
            "{{\"type\":\"item_completed\",\"id\":\"a{turn}\",\"content\":{{\"kind\":\"assistant_message\",\"text\":\"Hello world\"}}}}"
        ));
        line(format!(
            "{{\"type\":\"item_started\",\"id\":\"c{turn}\",\"content\":{{\"kind\":\"command_execution\",\"command\":\"ls\",\"output\":\"\",\"exit_code\":null,\"status\":\"in_progress\"}}}}"
        ));
        for chunk in ["one\\n", "two\\n"] {
            line(format!(
                "{{\"type\":\"delta\",\"item_id\":\"c{turn}\",\"kind\":\"command_output\",\"text\":\"{chunk}\"}}"
            ));
        }
        let output = if turn % 2 == 0 {
            "one\\ntwo\\n"
        } else {
            "one… 4 bytes omitted"
        };
        line(format!(
            "{{\"type\":\"item_completed\",\"id\":\"c{turn}\",\"content\":{{\"kind\":\"command_execution\",\"command\":\"ls\",\"output\":\"{output}\",\"exit_code\":0,\"status\":\"completed\"}}}}"
        ));
        line(format!(
            "{{\"type\":\"delta\",\"item_id\":\"r{turn}\",\"kind\":\"reasoning_text\",\"text\":\"redacted\"}}"
        ));
        line(format!(
            "{{\"type\":\"turn_completed\",\"turn_id\":\"t{turn}\",\"status\":\"completed\",\"usage\":null}}"
        ));
    }
    log.into_bytes()
}

fn older_data_dir(logs: &[(&str, Vec<u8>)]) -> DataDir {
    let dir = DataDir::new();
    let db = db::Db::open(&dir.path().join(DB_FILE), Some(db::V1_SCHEMA)).unwrap();
    db.write(|db, conn| {
        db.execute(
            conn,
            "CREATE TABLE kept_worktrees (path TEXT PRIMARY KEY)",
            (),
        )?;
        for (id, log) in logs {
            let meta = meta_at(id, "/w");
            db.execute(
                conn,
                "INSERT INTO sessions (id, body) VALUES (?1, ?2)",
                (*id, serde_json::to_vec(&meta).unwrap()),
            )?;
            for (pos, line) in segments(log).enumerate() {
                db.execute(
                    conn,
                    "INSERT INTO events (session_id, position, line) VALUES (?1, ?2, ?3)",
                    (*id, pos as i64, line),
                )?;
            }
        }
        db.execute(conn, "PRAGMA user_version = 1", ())
    })
    .unwrap();
    db.checkpoint().unwrap();
    dir
}

fn copy_data_dir(from: &DataDir) -> DataDir {
    let dir = DataDir::new();
    fs::copy(from.path().join(DB_FILE), dir.path().join(DB_FILE)).unwrap();
    dir
}

fn storage_pass(store: &SessionStore, limit: usize) -> usize {
    let committed = std::cell::Cell::new(0);
    let commit = |step: StorageStep| {
        if committed.get() == limit {
            return None;
        }
        committed.set(committed.get() + 1);
        Some(store.commit_storage_step(step).unwrap())
    };
    let work = store.storage_work().unwrap();
    if work.dictionary
        && let Some(step) = store.prepare_dictionary().unwrap()
        && commit(step).is_none()
    {
        return committed.get();
    }
    for id in &work.moves {
        let Some(mut plan) = store.plan_move(id).unwrap() else {
            continue;
        };
        while let Ok(step) = store.prepare_move_chunk(&mut plan).unwrap() {
            match commit(step) {
                None => return committed.get(),
                Some(StepOutcome::Moved { done: false, .. }) => {}
                Some(_) => break,
            }
        }
    }
    store.retire_source().unwrap();
    for id in store.threads_to_compact().unwrap() {
        let mut plan = store.plan_compaction(&id).unwrap();
        loop {
            if committed.get() == limit {
                return committed.get();
            }
            committed.set(committed.get() + 1);
            if store.compact(&mut plan).unwrap().is_some() {
                break;
            }
        }
    }
    for step in store
        .prepare_sweep(std::time::SystemTime::UNIX_EPOCH)
        .unwrap()
    {
        if commit(step).is_none() {
            return committed.get();
        }
    }
    committed.get()
}

#[derive(Debug, PartialEq)]
struct Observed {
    fold: tcode_core::session::Timeline,
    anchors: Vec<(u64, String)>,
    search: Vec<crate::session_search::SearchableEntry>,
    window: Vec<(u64, StoredEvent)>,
}

fn observe(store: &SessionStore, id: &str) -> Observed {
    let log = store.read_log(id).unwrap();
    let indexed = crate::thread_index::IndexedLog::build(&log);
    let read = store.snapshot_log(id).unwrap();
    let mut window = Vec::new();
    read.visit_projected_rows(
        0..read.end,
        true,
        "observe",
        usize::MAX,
        |r| Cow::Borrowed(r),
        |pos, r| {
            if !matches!(
                r.event,
                AgentEvent::Delta { .. } | AgentEvent::TurnChangesUpdated { .. }
            ) {
                window.push((pos, r));
            }
            true
        },
    )
    .unwrap();
    Observed {
        fold: tcode_core::session::Timeline::fold_stored(&log.records),
        anchors: indexed
            .entries()
            .map(|(pos, e)| (pos, e.id.clone()))
            .collect(),
        search: crate::session_search::extract_searchable_entries(&log),
        window,
    }
}

#[test]
fn an_older_store_moves_in_the_background_and_every_thread_reads_back_the_same() {
    let logs = [
        ("images", images_log()),
        ("codex", SNAPSHOT_LOG.to_vec()),
        ("mixed", MIXED_LOG.to_vec()),
        (
            "turns",
            include_bytes!("fixtures/turn-index.jsonl").to_vec(),
        ),
        (
            "tools",
            include_bytes!("fixtures/legacy-tool-output.jsonl").to_vec(),
        ),
        (
            "items",
            include_bytes!("fixtures/legacy-codex-items.jsonl").to_vec(),
        ),
        ("stream", stream_log(2)),
    ];
    let dir = older_data_dir(&logs);
    let store = dir.store();
    store.open().unwrap();
    let version = |path: &Path| db::Db::open(path, None).unwrap().user_version().unwrap();
    assert!(dir.path().join(source::SOURCE_FILE).exists());
    let mut before = HashMap::new();
    for (id, log) in &logs {
        assert_eq!(
            &store.read_event_log(id).unwrap(),
            log,
            "{id} before moving"
        );
        before.insert(*id, observe(&store, id));
    }

    assert!(storage_pass(&store, usize::MAX) > 0);
    store.close().unwrap();
    assert!(!dir.path().join(source::SOURCE_FILE).exists());
    assert_eq!(version(&dir.path().join(DB_FILE)), SCHEMA_VERSION);
    let store = dir.store();
    for (id, log) in &logs {
        assert_eq!(observe(&store, id), before[id], "{id}");
        let expected: Vec<u8> = match *id {
            "codex" => {
                let mut rows: Vec<&[u8]> = segments(log).collect();
                rows[1] = b"{\"type\":\"turn_changes_updated\",\"turn_id\":\"t1\",\"changes\":[{\"path\":\"f\",\"kind\":\"modify\",\"diff\":null}],\"completeness\":\"exact\"}\n";
                rows[6] = b"{\"author\":{\"device_id\":\"phone\",\"name\":\"Alice\"},\"ts\":6,\"event\":{\"type\":\"turn_changes_updated\",\"turn_id\":\"t2\",\"changes\":[{\"path\":\"g\",\"kind\":\"create\",\"diff\":null}],\"completeness\":\"exact\"}}\n";
                rows.concat()
            }
            "stream" => String::from_utf8(log.clone())
                .unwrap()
                .lines()
                .filter(|l| {
                    !(l.contains("\"text\":\"lo \"")
                        || l.contains("\"text\":\"world\"")
                        || l.contains("\"item_id\":\"c0\""))
                })
                .map(|l| l.replace("\"text\":\"Hel\"", "\"text\":\"\"") + "\n")
                .collect::<String>()
                .into_bytes(),
            _ => log.clone(),
        };
        assert_eq!(store.read_event_log(id).unwrap(), expected, "{id}");
        assert_eq!(decoded_rows(&store, id).1, 0, "{id}");
    }
    let blobs = crate::fs_tree::tree_size(&dir.path().join("blobs/sha256")).unwrap();
    let images: u64 = [10_000, 38_000, 30_000, 21_000, 5_000, 3_100].iter().sum();
    assert_eq!(
        blobs, images,
        "one file per image, however often a row names it"
    );
    assert!(store.threads_to_compact().unwrap().is_empty());
    assert_eq!(
        storage_pass(&store, usize::MAX),
        0,
        "a second pass has nothing to do"
    );
}

#[test]
fn an_interrupted_storage_pass_resumes_and_converges() {
    let logs = [("stream", stream_log(200)), ("images", images_log())];
    let older = older_data_dir(&logs);
    let read_all = |store: &SessionStore| {
        logs.iter()
            .map(|(id, _)| decoded_rows(store, id).0)
            .collect::<Vec<_>>()
    };
    let reference = copy_data_dir(&older);
    let store = reference.store();
    let commits = storage_pass(&store, usize::MAX);
    assert!(
        commits > 4,
        "{commits} commits leave too few places to stop"
    );
    assert!(
        store
            .run("dictionary", |st| Ok(st.codec().has_dictionary()))
            .unwrap(),
        "enough rows to train a dictionary"
    );
    let expected = read_all(&store);
    store.close().unwrap();
    for stop in 0..commits {
        let dir = copy_data_dir(&older);
        let store = dir.store();
        assert_eq!(storage_pass(&store, stop), stop);
        store.close().unwrap();
        let store = dir.store();
        storage_pass(&store, usize::MAX);
        assert_eq!(read_all(&store), expected, "stopped after {stop} commits");
        store.close().unwrap();
        assert!(
            !dir.path().join(source::SOURCE_FILE).exists(),
            "stopped after {stop}"
        );
    }
}

#[test]
fn a_thread_written_while_it_moves_loses_nothing() {
    let logs = [
        ("appended", images_log()),
        ("replaced", images_log()),
        ("forked", stream_log(3)),
    ];
    let dir = older_data_dir(&logs);
    let store = dir.store();
    store.open().unwrap();
    let chunk = |id: &str| {
        store
            .prepare_move_chunk(&mut store.plan_move(id).unwrap().unwrap())
            .unwrap()
            .unwrap()
    };

    let appended = chunk("appended");
    store
        .append_event("appended", 99, &ev::turn_started("after"))
        .unwrap();
    assert!(matches!(
        store.commit_storage_step(appended).unwrap(),
        StepOutcome::Moved { done: true, .. }
    ));
    let mut expected = images_log();
    expected.extend_from_slice(
        b"{\"ts\":99,\"event\":{\"type\":\"turn_started\",\"turn_id\":\"after\"}}\n",
    );
    assert_eq!(store.read_event_log("appended").unwrap(), expected);

    let replaced = chunk("replaced");
    store
        .apply(&[Mutation::replace_event_log(
            "replaced",
            SNAPSHOT_LOG.to_vec(),
        )])
        .unwrap();
    assert_eq!(
        store.commit_storage_step(replaced).unwrap(),
        StepOutcome::Stale
    );

    let forked = chunk("forked");
    store
        .apply(&[
            Mutation::clone_events("forked", "fork"),
            Mutation::clone_events_to("forked", "partial", CloneBound::ThroughTurnOpening(0)),
            Mutation::remove_session("forked"),
        ])
        .unwrap();
    assert_eq!(
        store.commit_storage_step(forked).unwrap(),
        StepOutcome::Stale
    );
    assert_eq!(
        store.read_event_log("fork").unwrap(),
        logs[2].1,
        "the fork reads the rows still to move"
    );
    assert!(
        logs[2]
            .1
            .starts_with(&store.read_event_log("partial").unwrap()),
        "a partial copy reads only its own"
    );
    assert!(store.read_event_log("partial").unwrap().len() < logs[2].1.len());

    storage_pass(&store, usize::MAX);
    assert!(!dir.path().join(source::SOURCE_FILE).exists());
    assert_eq!(
        fold_rows(segments(&store.read_event_log("replaced").unwrap())),
        fold_rows(segments(SNAPSHOT_LOG)),
        "the replacement"
    );
    assert!(store.read_event_log("forked").unwrap().is_empty());
    let fork = store.read_log("fork").unwrap();
    assert_eq!(
        tcode_core::session::Timeline::fold_stored(&fork.records),
        fold_rows(segments(&logs[2].1))
    );
    let files = || {
        fs::read_dir(dir.path().join("blobs/sha256"))
            .unwrap()
            .count()
    };
    let named = files();
    let after_every_blob = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(u32::MAX.into());
    let sweep = || -> usize {
        store
            .prepare_sweep(after_every_blob)
            .unwrap()
            .into_iter()
            .map(|step| match store.commit_storage_step(step).unwrap() {
                StepOutcome::Swept { files, .. } => files,
                other => panic!("{other:?}"),
            })
            .sum()
    };
    assert_eq!(
        sweep(),
        0,
        "every blob the stale chunk wrote is also the appended thread's"
    );
    assert_eq!(files(), named);
    store
        .apply(&[Mutation::remove_session("appended")])
        .unwrap();
    assert_eq!(sweep(), 6, "the removed thread's images");
    for id in ["replaced", "fork"] {
        assert_eq!(decoded_rows(&store, id).1, 0, "{id}");
    }
}

#[test]
fn an_interrupted_switch_starts_over_and_an_older_build_never_opens_a_partial_store() {
    let logs = [("images", images_log())];
    let dir = older_data_dir(&logs);
    fs::hard_link(
        dir.path().join(DB_FILE),
        dir.path().join(source::SOURCE_FILE),
    )
    .unwrap();
    fs::write(dir.path().join("tcode.db.next"), b"half written").unwrap();
    let store = dir.store();
    assert_eq!(store.read_event_log("images").unwrap(), logs[0].1);
    store.close().unwrap();
    let version = db::Db::open(&dir.path().join(DB_FILE), None)
        .unwrap()
        .user_version()
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
    assert_ne!(version, db::V1_VERSION, "what an older build opens");
    assert!(!dir.path().join("tcode.db.next").exists());

    let dir = older_data_dir(&logs);
    fs::write(dir.path().join(source::SOURCE_FILE), b"someone else's").unwrap();
    let store = dir.store();
    assert_eq!(store.read_event_log("images").unwrap(), logs[0].1);
    store.close().unwrap();
    let aside: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().into_string().ok())
        .filter(|n| n.starts_with("tcode.db.v1."))
        .collect();
    assert_eq!(aside.len(), 1);
    assert_eq!(
        fs::read(dir.path().join(&aside[0])).unwrap(),
        b"someone else's"
    );
}

#[test]
fn a_tcode_db_from_before_queued_messages_keeps_a_thread_queue() {
    let dir = DataDir::new();
    let store = dir.store();
    store.upsert_meta(&meta_at("thread", dir.path())).unwrap();
    store.close().unwrap();
    let db = db::Db::open(&dir.path().join(DB_FILE), None).unwrap();
    db.write(|db, c| db.execute(c, "DROP TABLE queued_messages", ()).map(drop))
        .unwrap();
    db.checkpoint().unwrap();
    drop(db);

    let message = |text: &str, not_before| tcode_core::session::StoredQueuedMessage {
        origin: tcode_core::session::MessageOrigin::Human,
        author: None,
        space: None,
        reach: None,
        text: text.into(),
        relay_transcript: None,
        attachments: Vec::new(),
        not_before,
        effort: None,
        sender: None,
        sent_at: None,
        message_id: None,
        due: None,
        steer_when_running: false,
        kind: tcode_core::session::QueuedMessageKind::User,
        unconfirmed: false,
        delivery_key: None,
    };
    let queue = vec![
        message("queued", None),
        message("scheduled", Some(1_700_000_000_000)),
    ];
    let store = dir.store();
    store
        .apply(&[Mutation::replace_queue("thread", queue.clone())])
        .unwrap();
    store.close().unwrap();
    assert_eq!(
        dir.store().load_queued_messages().unwrap(),
        HashMap::from([("thread".to_owned(), queue)])
    );
}

#[test]
fn a_queued_message_a_released_version_stored_is_still_read() {
    let dir = DataDir::new();
    let store = dir.store();
    store.upsert_meta(&meta_at("thread", dir.path())).unwrap();
    store.close().unwrap();
    let db = db::Db::open(&dir.path().join(DB_FILE), None).unwrap();
    db.write(|db, c| {
        db.execute(
            c,
            "INSERT INTO queued_messages (thread_id, position, body) VALUES (?1, ?2, ?3)",
            (
                "thread",
                0_i64,
                br#"{"origin":"human","text":"queued","kind":"user"}"#.to_vec(),
            ),
        )
        .map(drop)
    })
    .unwrap();
    db.checkpoint().unwrap();
    drop(db);

    let queues = dir.store().load_queued_messages().unwrap();
    let read: Vec<_> = queues["thread"]
        .iter()
        .map(|message| (message.text.as_str(), message.delivery_key.as_deref()))
        .collect();
    assert_eq!(read, [("queued", None)]);
}

#[test]
fn usage_survives_transcript_rewrites_session_removal_and_log_cleanup() {
    use crate::usage::{UsageWindow, scan};
    use tcode_protocol::{UsageScan, UsageSource, UsageSourceStatus, UsageUnavailable};

    let dir = DataDir::new();
    let home = dir.path().join("claude");
    let transcript = home.join("projects/project/s.jsonl");
    let fixture = include_str!("../usage/fixtures/claude.jsonl");
    let initial = fixture.lines().take(2).collect::<Vec<_>>().join("\n");
    fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    fs::write(&transcript, initial).unwrap();
    let rescan = |store: &SessionStore, account: &str| {
        let state = UsageScan {
            sources: [account, "alias"]
                .map(|id| UsageSource {
                    provider: ProviderKind::ClaudeCode,
                    profile_id: Some(id.into()),
                    status: UsageSourceStatus::Scanning,
                })
                .into(),
            completed_at: None,
        };
        scan(
            store,
            state,
            |_, _| {
                Ok(agent::LaunchEnv {
                    home: Some(home.clone()),
                    ..Default::default()
                })
            },
            |_| {},
        )
    };
    let store = dir.store();
    let mut session = meta_at("s", "/project");
    session.provider = ProviderKind::ClaudeCode;
    store.upsert_meta(&session).unwrap();
    let sources = rescan(&store, "work").sources;
    assert_eq!(sources[0].status, UsageSourceStatus::Ready);
    assert_eq!(
        sources[1].status,
        UsageSourceStatus::Unavailable(UsageUnavailable::SharedDirectory)
    );
    fs::write(&transcript, fixture).unwrap();
    rescan(&store, "work");
    fs::rename(&transcript, transcript.with_file_name("resumed.jsonl")).unwrap();
    rescan(&store, "work");
    store.remove_session("s").unwrap();
    store.close().unwrap();
    fs::remove_dir_all(home.join("projects")).unwrap();
    let store = dir.store();
    assert_eq!(
        rescan(&store, "work").sources[0].status,
        UsageSourceStatus::Unavailable(UsageUnavailable::NoLogs)
    );

    let t = 1_767_312_000_000;
    let window = UsageWindow::new(vec![t, t + 60_000, t + 120_000, t + 180_000]).unwrap();
    let roots = HashMap::from([
        (PathBuf::from("/"), "outer".into()),
        (PathBuf::from("/project"), "inner".into()),
    ]);
    let prices = crate::usage::UsagePrices::default();
    let overrides = BTreeMap::from([(
        "advisor".into(),
        tcode_core::settings::UsagePrice {
            input: 1.0,
            output: 2.0,
            cache_read: None,
            cache_write: None,
        },
    )]);
    let report = window.report(&store, roots, &prices, &overrides).unwrap();
    let cost = report.total.cost.unwrap();
    assert!((cost.total_usd() - 0.114496).abs() < 1e-12);
    assert_eq!(cost.unpriced_records, 2);
    assert_eq!(
        cost.unpriced_tokens,
        4 + 21449 + 200899 + 612 + 2 + 316716 + 33564 + 2933
    );
    assert_eq!(report.accounts[0].usage.cost, Some(cost));
    assert_eq!(report.projects[0].usage.cost, Some(cost));
    assert_eq!(report.models[0].usage.cost.unwrap().unpriced_records, 2);
    assert_eq!(
        report.models[1].usage.cost.unwrap().total_usd(),
        cost.total_usd()
    );
    assert_eq!(
        report.buckets[1].cost.unwrap().total_usd(),
        cost.total_usd()
    );
    assert_eq!(report.accounts[0].profile_id, "work");
    assert_eq!(report.projects[0].project_id.as_deref(), Some("inner"));
    assert_eq!(report.total.sessions, 1);
    assert_eq!(report.models[0].model.as_deref(), Some("executor"));
    assert_eq!(report.models[1].model.as_deref(), Some("advisor"));
    assert_eq!(report.models[1].usage.tokens.reasoning, None);
    assert_eq!(report.buckets[0].sessions, 0);
    assert_eq!(report.buckets[1].tokens.uncached_input, Some(4 + 105244));
    let last = report.buckets[2].tokens;
    assert_eq!(last.total(), 2 + 316716 + 33564 + 2933);
    assert_eq!(last.cache_write_1h, Some(33564));
    assert_eq!(last.reasoning, Some(1180));
    let first = UsageWindow::new(vec![t + 60_000, t + 120_000])
        .unwrap()
        .report(&store, HashMap::new(), &prices, &overrides)
        .unwrap();
    assert_eq!(first.total, report.buckets[1]);
    assert_eq!(first.projects[0].project_id, None);

    let other = home.join("projects/personal/s.jsonl");
    fs::create_dir_all(other.parent().unwrap()).unwrap();
    let message = fixture
        .lines()
        .next()
        .unwrap()
        .replace("radvisor", "rpersonal")
        .replace("madvisor", "mpersonal");
    fs::write(other, message).unwrap();
    rescan(&store, "personal");
    let both = window
        .report(&store, HashMap::new(), &prices, &overrides)
        .unwrap();
    assert_eq!(both.accounts[0].profile_id, "work");
    assert_eq!(both.accounts[0].buckets, report.buckets);
    assert_eq!(both.accounts[1].profile_id, "personal");
    assert_eq!(
        both.accounts[1].buckets,
        [
            report.buckets[0].clone(),
            first.total,
            report.buckets[0].clone()
        ]
    );
    assert_eq!(both.buckets[1].sessions, 2);
    assert_eq!(
        both.buckets[1].cost.unwrap().total_usd(),
        2. * cost.total_usd()
    );
}

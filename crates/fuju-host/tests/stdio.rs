use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use serde_json::{Value, json};

fn exchange(profile: &Path, requests: &[Value]) -> Vec<Value> {
    let mut child = tcode_services::process::command(env!("CARGO_BIN_EXE_tcode-fuju-host"))
        .env("TCODE_DATA_DIR", profile)
        .env("TERM", "dumb")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for request in requests {
        writeln!(input, "{request}").unwrap();
    }
    drop(input);
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn closing_the_fuju_client_flushes_projects_for_the_next_window() {
    let profile = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let create = json!({"id":9,"payload":{"type":"command","content":{"type":"create_project","content":{"root":project.path()}}}});
    let replies = exchange(profile.path(), &[create]);
    let id = replies
        .iter()
        .find(|r| r["type"] == "ack" && r["content"]["id"] == 9)
        .and_then(|r| r["content"]["result"]["Ok"]["content"].as_str())
        .unwrap();
    let index = json!({"id":37,"payload":{"type":"subscribe","content":{"topic":{"type":"index"},"after":null}}});
    let hosting = json!({"id":38,"payload":{"type":"subscribe","content":{"topic":{"type":"hosting"},"after":null}}});
    let replies = exchange(profile.path(), &[index, hosting]);
    let snapshot = replies
        .iter()
        .find(|r| r["content"]["event"]["type"] == "index_snapshot")
        .unwrap();
    assert!(
        snapshot["content"]["event"]["content"]["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == id)
    );
    let remote = replies
        .iter()
        .find(|r| r["content"]["request_id"] == 38)
        .unwrap();
    assert_eq!(remote["content"]["event"]["content"]["enabled"], false);
    assert!(remote["content"]["event"]["content"]["invite"].is_null());
}

#[test]
fn the_gui_can_retry_a_failed_legacy_upgrade_and_read_the_imported_thread() {
    use std::io::{BufRead, BufReader};

    let profile = tempfile::tempdir().unwrap();
    let start = || {
        tcode_services::process::command(env!("CARGO_BIN_EXE_tcode-fuju-host"))
            .arg("--gui")
            .env("TCODE_DATA_DIR", profile.path())
            .env("TERM", "dumb")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let index = profile.path().join("sessions.json");
    let log = profile.path().join("saved.jsonl");
    let record = r#"{"ts":1,"event":{"type":"turn_started","turn_id":"existing"}}"#;
    std::fs::write(&log, format!("{record}\n")).unwrap();
    std::fs::write(&index, "invalid legacy index").unwrap();

    let mut child = start();
    let states: Vec<Value> = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
        .collect();
    assert!(!child.wait().unwrap().success());
    assert_eq!(states.first().unwrap()["content"]["state"], "migrating");
    assert_eq!(states.last().unwrap()["content"]["state"], "failed");
    assert!(log.exists() && !profile.path().join("tcode.db").exists());

    std::fs::write(
        &index,
        json!({"projects":[],"sessions":[{"id":"saved","title":"Saved thread",
        "provider":"codex","cwd":"/work/fixture","created_at":1,"updated_at":2}]})
        .to_string(),
    )
    .unwrap();
    let mut child = start();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut phases = vec![];
    loop {
        let frame: Value = serde_json::from_str(&output.next().unwrap().unwrap()).unwrap();
        if frame["content"]["state"] == "ready" {
            assert_eq!(frame["content"]["continue"], true);
            break;
        }
        if let Some(phase) = frame["content"]["phase"].as_str() {
            phases.push(phase.to_owned());
        }
    }
    assert!(phases.iter().any(|phase| phase == "importing"));
    let mut input = child.stdin.take().unwrap();
    writeln!(input, "continue").unwrap();
    writeln!(
        input,
        "{}",
        json!({"id":7,"payload":{"type":"query","content":{"type":"session_history_page",
        "content":{"session_id":"saved","before":1,"limit":1}}}})
    )
    .unwrap();
    input.flush().unwrap();
    let response: Value = output
        .map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap())
        .find(|frame| frame["content"]["id"] == 7)
        .unwrap();
    assert_eq!(
        response["content"]["result"]["Ok"]["content"]["records"][0]["event"]["turn_id"],
        "existing"
    );
    drop(input);
    assert!(child.wait().unwrap().success());
}

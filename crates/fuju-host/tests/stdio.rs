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

use serde_json::Value;
use tcode_protocol::{PullRequestFile, PullRequestFileText, PullRequestPatch};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Change {
    pub(super) path: String,
    pub(super) previous_path: Option<String>,
    pub(super) kind: agent::FileChangeKind,
    pub(super) object: Option<String>,
    pub(super) tracking: Option<u64>,
}

fn relative(path: &str) -> String {
    path.trim_start_matches('/').to_owned()
}

pub(super) fn change(entry: &Value) -> Option<Change> {
    let item = &entry["item"];
    if item["isFolder"].as_bool() == Some(true) || item["gitObjectType"].as_str() == Some("tree") {
        return None;
    }
    let path = relative(item["path"].as_str()?);
    let change_type = entry["changeType"].as_str().unwrap_or_default();
    let has = |kind: &str| change_type.split(',').any(|part| part.trim() == kind);
    let kind = if has("add") {
        agent::FileChangeKind::Create
    } else if has("delete") {
        agent::FileChangeKind::Delete
    } else if has("rename") {
        agent::FileChangeKind::Rename
    } else {
        agent::FileChangeKind::Modify
    };
    let previous_path = entry["originalPath"]
        .as_str()
        .or_else(|| entry["sourceServerItem"].as_str())
        .map(relative)
        .filter(|previous| *previous != path && kind == agent::FileChangeKind::Rename);
    Some(Change {
        tracking: entry["changeTrackingId"].as_u64(),
        object: (kind != agent::FileChangeKind::Delete)
            .then(|| item["objectId"].as_str().map(str::to_ascii_lowercase))
            .flatten(),
        path,
        previous_path,
        kind,
    })
}

pub(super) fn file(
    change: &Change,
    old: Option<PullRequestFileText>,
    new: Option<PullRequestFileText>,
) -> PullRequestFile {
    let side = |text: Option<PullRequestFileText>| match text {
        None | Some(PullRequestFileText::Missing) => Ok(String::new()),
        Some(PullRequestFileText::Text(text)) => Ok(text),
        Some(other) => Err(other),
    };
    let (patch, additions, deletions) = match (side(old), side(new)) {
        (Err(PullRequestFileText::Oversized), _) | (_, Err(PullRequestFileText::Oversized)) => {
            (PullRequestPatch::Oversized, None, None)
        }
        (Err(_), _) | (_, Err(_)) => (PullRequestPatch::Binary, None, None),
        (Ok(old), Ok(new)) => {
            let (patch, additions, deletions) = hunks(&old, &new);
            (patch, Some(additions), Some(deletions))
        }
    };
    PullRequestFile {
        path: change.path.clone(),
        previous_path: change.previous_path.clone(),
        kind: change.kind,
        additions,
        deletions,
        patch,
        url: None,
    }
}

fn hunks(old: &str, new: &str) -> (PullRequestPatch, u64, u64) {
    let (text, additions, deletions) = agent::unified_diff_hunks(
        old,
        new,
        agent::UnifiedDiffStyle {
            old_start: 1,
            new_start: 1,
            include_newlines: true,
            omit_unit_count: true,
        },
    );
    (PullRequestPatch::Hunks(text), additions, deletions)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_diff(old: &str, new: &str) -> (String, u64, u64) {
        let dir = std::env::temp_dir().join(format!("tcode-azure-diff-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("old"), old).unwrap();
        std::fs::write(dir.join("new"), new).unwrap();
        let output = crate::process::command("git")
            .current_dir(&dir)
            .args([
                "diff",
                "--no-index",
                "--no-color",
                "--no-ext-diff",
                "--diff-algorithm=histogram",
                "-U3",
                "old",
                "new",
            ])
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let text = String::from_utf8(output.stdout).unwrap();
        let hunks: String = text
            .find("\n@@")
            .map_or("", |at| &text[at + 1..])
            .split_inclusive('\n')
            .map(|line| match line.strip_prefix("@@ ") {
                Some(rest) => format!("@@ {} @@\n", rest.split(" @@").next().unwrap()),
                None => line.to_owned(),
            })
            .collect();
        let count = |sign: char| {
            hunks
                .lines()
                .filter(|line| line.starts_with(sign) && !line.starts_with("@@"))
                .count() as u64
        };
        (hunks.clone(), count('+'), count('-'))
    }

    #[test]
    fn hunks_are_the_ones_git_writes() {
        let lines = |count: usize| {
            (1..=count)
                .map(|line| format!("line {line}\n"))
                .collect::<String>()
        };
        let ten = lines(10);
        let twenty = lines(20);
        for (old, new) in [
            (ten.clone(), ten.replace("line 2\n", "line two\n")),
            (ten.clone(), ten.replace("line 5\n", "line five\n")),
            (
                twenty.clone(),
                twenty
                    .replace("line 3\n", "line three\n")
                    .replace("line 9\n", ""),
            ),
            (
                twenty.clone(),
                twenty
                    .replace("line 3\n", "")
                    .replace("line 15\n", "line 15\nextra\n"),
            ),
            (ten.clone(), ten.replace("line 10\n", "line ten")),
            (String::new(), "a\nb".to_owned()),
            (ten.clone(), String::new()),
        ] {
            let (patch, additions, deletions) = hunks(&old, &new);
            let (expected, added, removed) = git_diff(&old, &new);
            assert_eq!(
                patch,
                PullRequestPatch::Hunks(expected),
                "{old:?} -> {new:?}"
            );
            assert_eq!(
                (additions, deletions),
                (added, removed),
                "{old:?} -> {new:?}"
            );
        }
    }

    #[test]
    fn change_entries_read_as_azure_lists_them() {
        let page = serde_json::json!({ "changeEntries": [
            { "changeTrackingId": 1, "changeId": 1, "changeType": "add",
              "item": { "objectId": "ab12", "path": "/src/new.rs" } },
            { "changeTrackingId": 2, "changeId": 2, "changeType": "edit",
              "item": { "objectId": "cd34", "originalObjectId": "ef56", "path": "/README.md" } },
            { "changeTrackingId": 3, "changeId": 3, "changeType": "rename",
              "originalPath": "/docs/old.md",
              "item": { "objectId": "0a0b", "path": "/docs/new.md" } },
            { "changeTrackingId": 4, "changeId": 4, "changeType": "delete",
              "item": { "objectId": "9f9f", "path": "/gone.txt" } },
        ]});
        let changes: Vec<_> = page["changeEntries"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(change)
            .collect();
        let change =
            |path: &str, previous: Option<&str>, kind, object: Option<&str>, tracking| Change {
                path: path.into(),
                previous_path: previous.map(str::to_owned),
                kind,
                object: object.map(str::to_owned),
                tracking: Some(tracking),
            };
        assert_eq!(
            changes,
            [
                change(
                    "src/new.rs",
                    None,
                    agent::FileChangeKind::Create,
                    Some("ab12"),
                    1
                ),
                change(
                    "README.md",
                    None,
                    agent::FileChangeKind::Modify,
                    Some("cd34"),
                    2
                ),
                change(
                    "docs/new.md",
                    Some("docs/old.md"),
                    agent::FileChangeKind::Rename,
                    Some("0a0b"),
                    3
                ),
                change("gone.txt", None, agent::FileChangeKind::Delete, None, 4),
            ]
        );
    }
}

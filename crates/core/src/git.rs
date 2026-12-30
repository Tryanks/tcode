use std::collections::HashSet;

use agent::FileChange;

pub fn clone_folder_name(address: &str) -> Option<&str> {
    let address = address.trim();
    let path = if let Some((scheme, rest)) = address.split_once("://") {
        let named = !scheme.is_empty()
            && scheme
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte));
        named.then(|| rest.split_once('/'))??.1
    } else {
        let (host, path) = address.split_once(':')?;
        let remote = host.len() > 1
            && !host.contains(|c: char| matches!(c, '/' | '\\') || c.is_whitespace())
            && (host.contains('@') || path.contains('/') || path.ends_with(".git"));
        remote.then_some(path)?
    };
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix("/.git").unwrap_or(path);
    let name = path.rsplit('/').next()?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    (!matches!(name, "" | "." | "..") && !name.contains('\\')).then_some(name)
}

pub fn merge_file_changes_by_path<'a>(
    changes: impl IntoIterator<Item = &'a FileChange>,
) -> Vec<FileChange> {
    let mut merged: Vec<FileChange> = Vec::new();
    for change in changes {
        if let Some(existing) = merged.iter_mut().find(|item| item.path == change.path) {
            existing.kind = change.kind;
            if let Some(fragment) = &change.diff {
                let diff = existing.diff.get_or_insert_with(String::new);
                if !diff.is_empty() && !diff.ends_with('\n') {
                    diff.push('\n');
                }
                diff.push_str(fragment);
            }
        } else {
            merged.push(change.clone());
        }
    }
    merged
}

crate::serde_types! {
    pub struct GitFileEntry @eq { path: String, insertions: u32, deletions: u32 }

    pub struct GitStatus @eq @default {
        is_repo: bool, has_commits: bool, detached: bool, branch: Option<String>,
        is_default_branch: bool, has_working_tree_changes: bool, has_origin_remote: bool,
        has_upstream: bool, ahead: u32, behind: u32, changed_files: Vec<GitFileEntry>,
        ? github_repository: Option<String>,
    }
}

impl GitStatus {
    pub fn diverged(&self) -> bool {
        self.ahead > 0 && self.behind > 0
    }
}

crate::serde_types! {
    pub enum GitAction @eq @copy { Commit, CommitPush, Push, Pull, PublishBranch, InitializeGit }
}

impl GitAction {
    pub fn opens_commit_dialog(self) -> bool {
        matches!(self, GitAction::Commit | GitAction::CommitPush)
    }

    pub fn remote(self) -> bool {
        matches!(
            self,
            GitAction::CommitPush | GitAction::Push | GitAction::Pull | GitAction::PublishBranch
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHint {
    InProgress,
    Detached,
    NoCommits,
    NoRemote,
    Diverged,
    UpToDate,
    NoChanges,
    NoUpstream,
    Behind,
    NoAhead,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickAction {
    pub action: Option<GitAction>,
    pub label: GitAction,
    pub hint: Option<GitHint>,
    pub disabled: bool,
}

impl QuickAction {
    fn run(action: GitAction) -> Self {
        Self {
            action: Some(action),
            label: action,
            hint: None,
            disabled: false,
        }
    }

    fn hint(label: GitAction, hint: GitHint) -> Self {
        Self {
            action: None,
            label,
            hint: Some(hint),
            disabled: true,
        }
    }
}

pub fn quick_action(status: &GitStatus, is_busy: bool) -> QuickAction {
    if is_busy {
        return QuickAction::hint(GitAction::Commit, GitHint::InProgress);
    }
    if !status.is_repo {
        return QuickAction::run(GitAction::InitializeGit);
    }
    if status.detached {
        return QuickAction::hint(GitAction::Commit, GitHint::Detached);
    }
    let dirty = status.has_working_tree_changes;
    if !status.has_commits {
        if dirty {
            return QuickAction::run(GitAction::Commit);
        }
        return QuickAction::hint(GitAction::Commit, GitHint::NoCommits);
    }
    if dirty {
        if status.has_upstream {
            return QuickAction::run(GitAction::CommitPush);
        }
        return QuickAction::run(GitAction::Commit);
    }
    if !status.has_upstream {
        if status.has_origin_remote && status.branch.is_some() {
            return QuickAction::run(GitAction::PublishBranch);
        }
        return QuickAction::hint(GitAction::Commit, GitHint::NoRemote);
    }
    if status.diverged() {
        return QuickAction::hint(GitAction::Pull, GitHint::Diverged);
    }
    if status.behind > 0 {
        return QuickAction::run(GitAction::Pull);
    }
    if status.ahead > 0 {
        return QuickAction::run(GitAction::Push);
    }
    QuickAction::hint(GitAction::Commit, GitHint::UpToDate)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub action: GitAction,
    pub disabled: bool,
    pub hint: Option<GitHint>,
}

impl MenuItem {
    fn gated(action: GitAction, allowed: bool, hint: impl FnOnce() -> GitHint) -> Self {
        Self {
            action,
            disabled: !allowed,
            hint: (!allowed).then(hint),
        }
    }
}

pub fn local_controls(status: &GitStatus, is_busy: bool) -> (QuickAction, Vec<MenuItem>) {
    let mut items = menu_items(status, is_busy);
    items.retain(|item| !item.action.remote());
    let mut quick = quick_action(status, is_busy);
    if quick.label.remote() {
        let can_commit = !is_busy && status.has_working_tree_changes && !status.detached;
        quick = if can_commit {
            QuickAction::run(GitAction::Commit)
        } else {
            QuickAction::hint(GitAction::Commit, commit_disabled_hint(status))
        };
    }
    (quick, items)
}

pub fn menu_items(status: &GitStatus, is_busy: bool) -> Vec<MenuItem> {
    let mut items = idle_menu_items(status);
    if is_busy {
        for item in &mut items {
            item.disabled = true;
            item.hint = Some(GitHint::InProgress);
        }
    }
    items
}

fn idle_menu_items(status: &GitStatus) -> Vec<MenuItem> {
    if !status.is_repo {
        return vec![MenuItem {
            action: GitAction::InitializeGit,
            disabled: false,
            hint: None,
        }];
    }

    let mut items = Vec::new();
    let dirty = status.has_working_tree_changes;
    let can_commit = dirty && !status.detached;
    items.push(MenuItem::gated(GitAction::Commit, can_commit, || {
        commit_disabled_hint(status)
    }));

    let can_push =
        status.has_upstream && status.ahead > 0 && status.behind == 0 && !status.detached;
    items.push(MenuItem::gated(GitAction::Push, can_push, || {
        push_disabled_hint(status)
    }));

    let can_pull = status.has_upstream && status.behind > 0 && !status.diverged();
    if status.has_upstream {
        items.push(MenuItem::gated(GitAction::Pull, can_pull, || {
            pull_disabled_hint(status)
        }));
    }

    if !status.has_upstream && status.has_origin_remote {
        let can_publish = status.branch.is_some();
        items.push(MenuItem::gated(
            GitAction::PublishBranch,
            can_publish,
            || GitHint::Detached,
        ));
    }

    items
}

fn commit_disabled_hint(status: &GitStatus) -> GitHint {
    if status.detached {
        GitHint::Detached
    } else {
        GitHint::NoChanges
    }
}

fn push_disabled_hint(status: &GitStatus) -> GitHint {
    if status.detached {
        GitHint::Detached
    } else if !status.has_upstream && !status.has_origin_remote {
        GitHint::NoRemote
    } else if !status.has_upstream {
        GitHint::NoUpstream
    } else if status.diverged() {
        GitHint::Diverged
    } else if status.behind > 0 {
        GitHint::Behind
    } else {
        GitHint::NoAhead
    }
}

fn pull_disabled_hint(status: &GitStatus) -> GitHint {
    if status.diverged() {
        GitHint::Diverged
    } else {
        GitHint::UpToDate
    }
}

pub fn included_paths(all: &[GitFileEntry], excluded: &HashSet<String>) -> Option<Vec<String>> {
    if excluded.is_empty() {
        return None;
    }
    Some(
        all.iter()
            .filter(|f| !excluded.contains(&f.path))
            .map(|f| f.path.clone())
            .collect(),
    )
}

pub fn sanitize_branch_fragment(raw: &str) -> String {
    let is_valid =
        |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '/' | '_' | '-');
    let is_edge_trim = |c: char| matches!(c, '.' | '/' | '_' | '-' | ' ' | '\t' | '\n' | '\r');

    let lowered: String = raw
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| !matches!(c, '\'' | '"' | '`'))
        .collect();
    let normalized = lowered.trim_matches(is_edge_trim);

    let mut out = String::with_capacity(normalized.len());
    let mut in_invalid_run = false;
    for ch in normalized.chars() {
        if is_valid(ch) {
            out.push(ch);
            in_invalid_run = false;
        } else if !in_invalid_run {
            out.push('-');
            in_invalid_run = true;
        }
    }

    let mut collapsed = String::with_capacity(out.len());
    let mut prev: Option<char> = None;
    for ch in out.chars() {
        if matches!(ch, '/' | '-') && prev == Some(ch) {
            continue;
        }
        collapsed.push(ch);
        prev = Some(ch);
    }

    let trimmed = collapsed.trim_matches(|c| matches!(c, '.' | '/' | '_' | '-'));
    let capped: String = trimmed.chars().take(48).collect();
    let capped = capped.trim_end_matches(['.', '/', '_', '-']);
    if capped.is_empty() {
        "update".to_string()
    } else {
        capped.to_string()
    }
}

pub fn feature_branch_name(subject: &str) -> String {
    format!("tcode/{}", sanitize_branch_fragment(subject))
}

const COMMIT_PATCH_MAX: usize = 8_000;

pub fn build_commit_prompt(stat: &str, patch: &str) -> String {
    let patch = if patch.len() > COMMIT_PATCH_MAX {
        let mut cut = COMMIT_PATCH_MAX;
        while !patch.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}\n… (patch truncated)", &patch[..cut])
    } else {
        patch.to_string()
    };
    format!(
        "You write concise git commit messages.\n\
         Write a single conventional commit message for the staged changes below.\n\
         Rules:\n\
         - subject line must be imperative mood, at most 72 characters, no trailing period\n\
         - optionally add a short body after a blank line\n\
         - output ONLY the commit message text — no explanation, no code fences\n\
         \n\
         Diff stat:\n{stat}\n\
         \n\
         Patch:\n{patch}\n",
    )
}

pub fn parse_status(
    porcelain: &str,
    numstat: &[(String, u32, u32)],
    default_branch: Option<&str>,
    has_origin_remote: bool,
) -> GitStatus {
    let mut branch: Option<String> = None;
    let mut detached = false;
    let mut has_commits = true;
    let mut has_upstream = false;
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let mut has_working_tree_changes = false;
    let mut paths: Vec<String> = Vec::new();

    let mut records = porcelain.split('\0').filter(|record| !record.is_empty());
    while let Some(line) = records.next() {
        if let Some(value) = line.strip_prefix("# branch.oid ") {
            if value.trim() == "(initial)" {
                has_commits = false;
            }
        } else if let Some(value) = line.strip_prefix("# branch.head ") {
            let value = value.trim();
            if value == "(detached)" {
                detached = true;
                branch = None;
            } else {
                branch = Some(value.to_string());
            }
        } else if line.starts_with("# branch.upstream ") {
            has_upstream = true;
        } else if let Some(value) = line.strip_prefix("# branch.ab ") {
            let (a, b) = parse_branch_ab(value.trim());
            ahead = a;
            behind = b;
        } else if !line.starts_with('#') {
            has_working_tree_changes = true;
            paths.extend(parse_porcelain_path(line));
            if line.starts_with("2 ") {
                records.next();
            }
        }
    }

    let mut numstat_map: std::collections::HashMap<&str, (u32, u32)> =
        std::collections::HashMap::new();
    for (path, insertions, deletions) in numstat {
        let delta = numstat_map.entry(path.as_str()).or_default();
        delta.0 += insertions;
        delta.1 += deletions;
    }
    paths.sort();
    let changed_files = paths
        .into_iter()
        .map(|path| {
            let (insertions, deletions) = numstat_map.get(path.as_str()).copied().unwrap_or((0, 0));
            GitFileEntry {
                path,
                insertions,
                deletions,
            }
        })
        .collect();

    let is_default_branch = branch.is_some() && branch.as_deref() == default_branch;

    GitStatus {
        is_repo: true,
        has_commits,
        detached,
        branch,
        is_default_branch,
        has_working_tree_changes,
        has_origin_remote,
        has_upstream,
        ahead,
        behind,
        changed_files,
        github_repository: None,
    }
}

fn parse_branch_ab(value: &str) -> (u32, u32) {
    let mut ahead = 0;
    let mut behind = 0;
    for token in value.split_whitespace() {
        if let Some(rest) = token.strip_prefix('+') {
            ahead = rest.parse().unwrap_or(0);
        } else if let Some(rest) = token.strip_prefix('-') {
            behind = rest.parse().unwrap_or(0);
        }
    }
    (ahead, behind)
}

fn parse_porcelain_path(line: &str) -> Option<String> {
    let path = match line.split_once(' ')? {
        ("?", path) => path,
        ("1", rest) => rest.splitn(8, ' ').nth(7)?,
        ("2", rest) => rest.splitn(9, ' ').nth(8)?,
        ("u", rest) => rest.splitn(10, ' ').nth(9)?,
        _ => return None,
    };
    Some(path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_git_address_names_its_folder_and_a_path_or_a_project_name_does_not() {
        for address in [
            "https://github.com/team/app",
            " https://github.com/team/app.git/ ",
            "https://token@example.org/team/app.git",
            "ssh://git@example.org:2222/team/app.git",
            "file:///srv/app/.git",
            "git@github.com:team/app.git",
            "git@github.com:app",
            "build-box:app.git",
        ] {
            assert_eq!(clone_folder_name(address), Some("app"), "{address}");
        }
        for typed in [
            "app",
            "app.git",
            "notes: today",
            "~/src/app",
            "/src/a:b/c",
            r"C:\src\app.git",
            "C:/src/app.git",
            "https://",
            "https://github.com",
            "https://github.com/",
        ] {
            assert_eq!(clone_folder_name(typed), None, "{typed}");
        }
    }

    fn dirty_upstream() -> GitStatus {
        GitStatus {
            is_repo: true,
            has_commits: true,
            has_working_tree_changes: true,
            has_upstream: true,
            has_origin_remote: true,
            branch: Some("feature/x".into()),
            ..Default::default()
        }
    }

    fn clean(edit: impl FnOnce(&mut GitStatus)) -> GitStatus {
        let mut s = GitStatus {
            has_working_tree_changes: false,
            ..dirty_upstream()
        };
        edit(&mut s);
        s
    }

    #[test]
    fn quick_action_selects_the_next_available_repository_operation() {
        let dirty = |edit: fn(&mut GitStatus)| {
            let mut s = dirty_upstream();
            edit(&mut s);
            s
        };
        for (label, status, action, hint) in [
            (
                "uninitialized",
                GitStatus::default(),
                GitAction::InitializeGit,
                None,
            ),
            (
                "dirty tracked",
                dirty_upstream(),
                GitAction::CommitPush,
                None,
            ),
            (
                "dirty untracked",
                dirty(|s| s.has_upstream = false),
                GitAction::Commit,
                None,
            ),
            ("ahead", clean(|s| s.ahead = 2), GitAction::Push, None),
            ("behind", clean(|s| s.behind = 3), GitAction::Pull, None),
            (
                "diverged",
                clean(|s| {
                    s.ahead = 1;
                    s.behind = 1;
                }),
                GitAction::Pull,
                Some(GitHint::Diverged),
            ),
            (
                "publish",
                clean(|s| s.has_upstream = false),
                GitAction::PublishBranch,
                None,
            ),
            (
                "no remote",
                clean(|s| {
                    s.has_upstream = false;
                    s.has_origin_remote = false;
                }),
                GitAction::Commit,
                Some(GitHint::NoRemote),
            ),
            (
                "detached",
                dirty(|s| s.detached = true),
                GitAction::Commit,
                Some(GitHint::Detached),
            ),
            (
                "initial dirty",
                dirty(|s| s.has_commits = false),
                GitAction::Commit,
                None,
            ),
            (
                "initial clean",
                clean(|s| s.has_commits = false),
                GitAction::Commit,
                Some(GitHint::NoCommits),
            ),
            (
                "up to date",
                clean(|_| {}),
                GitAction::Commit,
                Some(GitHint::UpToDate),
            ),
        ] {
            let exp = QuickAction {
                action: hint.is_none().then_some(action),
                label: action,
                hint,
                disabled: hint.is_some(),
            };
            assert_eq!(quick_action(&status, false), exp, "{label}");
            let busy = QuickAction {
                action: None,
                label: GitAction::Commit,
                hint: Some(GitHint::InProgress),
                disabled: true,
            };
            assert_eq!(quick_action(&status, true), busy, "{label}: busy");
        }
    }

    #[test]
    fn local_controls_offer_nothing_that_reaches_the_remote() {
        for (label, status, action, hint) in [
            (
                "dirty tracked",
                dirty_upstream(),
                Some(GitAction::Commit),
                None,
            ),
            (
                "ahead",
                clean(|s| s.ahead = 2),
                None,
                Some(GitHint::NoChanges),
            ),
        ] {
            let (quick, items) = local_controls(&status, false);
            assert_eq!((quick.action, quick.hint), (action, hint), "{label}");
            assert!(
                items.iter().all(|i| !i.action.remote()),
                "{label}: {items:?}"
            );
        }
    }

    #[test]
    fn repository_menu_offers_applicable_actions_and_explains_unavailable_ones() {
        let repo = |edit: fn(&mut GitStatus)| {
            let mut s = GitStatus {
                is_repo: true,
                has_commits: true,
                has_origin_remote: true,
                branch: Some("main".into()),
                ..Default::default()
            };
            edit(&mut s);
            s
        };
        for (label, status, expected) in [
            (
                "not a repo",
                GitStatus::default(),
                vec![(GitAction::InitializeGit, false, None)],
            ),
            (
                "unpublished",
                repo(|_| {}),
                vec![
                    (GitAction::Commit, true, Some(GitHint::NoChanges)),
                    (GitAction::Push, true, Some(GitHint::NoUpstream)),
                    (GitAction::PublishBranch, false, None),
                ],
            ),
            (
                "dirty and ahead",
                repo(|s| {
                    s.has_working_tree_changes = true;
                    s.has_upstream = true;
                    s.ahead = 2;
                }),
                vec![
                    (GitAction::Commit, false, None),
                    (GitAction::Push, false, None),
                    (GitAction::Pull, true, Some(GitHint::UpToDate)),
                ],
            ),
            (
                "behind",
                repo(|s| {
                    s.has_upstream = true;
                    s.behind = 2;
                }),
                vec![
                    (GitAction::Commit, true, Some(GitHint::NoChanges)),
                    (GitAction::Push, true, Some(GitHint::Behind)),
                    (GitAction::Pull, false, None),
                ],
            ),
            (
                "diverged",
                repo(|s| {
                    s.has_upstream = true;
                    s.ahead = 1;
                    s.behind = 2;
                }),
                vec![
                    (GitAction::Commit, true, Some(GitHint::NoChanges)),
                    (GitAction::Push, true, Some(GitHint::Diverged)),
                    (GitAction::Pull, true, Some(GitHint::Diverged)),
                ],
            ),
            (
                "detached",
                repo(|s| {
                    s.detached = true;
                    s.branch = None;
                }),
                vec![
                    (GitAction::Commit, true, Some(GitHint::Detached)),
                    (GitAction::Push, true, Some(GitHint::Detached)),
                    (GitAction::PublishBranch, true, Some(GitHint::Detached)),
                ],
            ),
        ] {
            let items = menu_items(&status, false);
            assert_eq!(
                items
                    .iter()
                    .map(|i| (i.action, i.disabled, i.hint))
                    .collect::<Vec<_>>(),
                expected,
                "{label}"
            );
            let busy = menu_items(&status, true);
            assert!(busy.iter().all(|i| i.disabled), "{label}");
            assert_eq!(
                busy.iter().map(|i| i.action).collect::<Vec<_>>(),
                items.iter().map(|i| i.action).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn commit_selection_distinguishes_all_some_and_no_files() {
        let files = ["a.rs", "b.rs", "c.rs"].map(|p| GitFileEntry {
            path: p.into(),
            insertions: 0,
            deletions: 0,
        });
        for (excluded, expected) in [
            (vec![], None),
            (vec!["b.rs"], Some(vec!["a.rs".into(), "c.rs".into()])),
            (vec!["a.rs", "b.rs", "c.rs"], Some(vec![])),
        ] {
            assert_eq!(
                included_paths(&files, &excluded.into_iter().map(String::from).collect()),
                expected
            );
        }
    }

    #[test]
    fn slug_generation() {
        assert_eq!(
            sanitize_branch_fragment("Add: Feature!! Foo"),
            "add-feature-foo"
        );
        assert_eq!(
            sanitize_branch_fragment("  --Weird__Name--  "),
            "weird__name"
        );
        assert_eq!(sanitize_branch_fragment("feat/thing bar"), "feat/thing-bar");
        assert_eq!(sanitize_branch_fragment("feat//a///b"), "feat/a/b");
        assert_eq!(sanitize_branch_fragment("***"), "update");
        assert_eq!(
            feature_branch_name("Fix the parser"),
            "tcode/fix-the-parser"
        );
        assert_eq!(
            feature_branch_name("feat: add toast system!"),
            "tcode/feat-add-toast-system"
        );
    }
}

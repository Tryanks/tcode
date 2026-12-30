use std::ffi::OsStr;
use std::path::Path;

use agent::{FileChange, FileChangeKind};
use tcode_core::git::{GitAction, GitStatus, parse_status};
pub use tcode_protocol::{GitDiffResult, GitDiffScope, GitFileText};

const MAX_RAW_DIFF_BYTES: usize = 200 * 1024;
pub const MAX_FILE_TEXT_BYTES: u64 = 512 * 1024;

const OLD_PREFIX: &str = "a/";
const NEW_PREFIX: &str = "b/";

fn patch_command() -> Vec<String> {
    vec![
        "diff".into(),
        "--no-ext-diff".into(),
        format!("--src-prefix={OLD_PREFIX}"),
        format!("--dst-prefix={NEW_PREFIX}"),
    ]
}

fn diff_args(revision: String, ignore_whitespace: bool) -> Vec<String> {
    let mut args = patch_command();
    args.push(revision);
    if ignore_whitespace {
        args.push("-w".into());
    }
    args.push("--".into());
    args
}

struct ParsedFileChange {
    change: FileChange,
    old_path: Option<String>,
    new_path: Option<String>,
}

pub(crate) fn git_command(cwd: &Path) -> std::process::Command {
    let mut command = crate::process::command("git");
    command.env("GIT_OPTIONAL_LOCKS", "0").current_dir(cwd);
    crate::proxy::apply_to_command(&mut command);
    command
}

fn git_output<S: AsRef<OsStr>>(cwd: &Path, args: &[S]) -> Result<std::process::Output, String> {
    git_command(cwd)
        .args(args)
        .output()
        .map_err(|error| error.to_string())
}

fn git_raw(cwd: &Path, args: &[String]) -> Result<Vec<u8>, String> {
    let out = git_output(cwd, args)?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub(crate) fn run_output(mut command: std::process::Command, what: &str) -> Result<String, String> {
    let out = command.output().map_err(|e| format!("git {what}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "git {what} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

pub(crate) fn run_git_os<S: AsRef<OsStr>>(cwd: &Path, args: &[S]) -> Result<String, String> {
    let mut command = git_command(cwd);
    command.args(args);
    run_output(command, &format_args(args))
}

fn format_args<S: AsRef<OsStr>>(args: &[S]) -> String {
    args.iter()
        .map(|arg| arg.as_ref().to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ")
}

fn append_capped(raw: &mut Vec<u8>, bytes: &[u8], truncated: &mut bool) {
    let remaining = MAX_RAW_DIFF_BYTES.saturating_sub(raw.len());
    raw.extend_from_slice(&bytes[..bytes.len().min(remaining)]);
    *truncated |= bytes.len() > remaining;
}

fn patch_path(value: &str, side_prefix: Option<&str>) -> Option<String> {
    let value = value.trim_end_matches('\t');
    let value = value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(value);
    if value == "/dev/null" {
        return None;
    }
    Some(
        side_prefix
            .and_then(|prefix| value.strip_prefix(prefix))
            .unwrap_or(value)
            .to_string(),
    )
}

fn split_git_patch(raw: &str, cwd: &Path, repo_prefix: &str) -> Vec<ParsedFileChange> {
    let mut sections = Vec::new();
    let mut current = String::new();
    for line in raw.lines() {
        if line.starts_with("diff --git ") && !current.is_empty() {
            sections.push(std::mem::take(&mut current));
        }
        if !current.is_empty() || line.starts_with("diff --git ") {
            current.push_str(line);
            current.push('\n');
        }
    }
    if !current.is_empty() {
        sections.push(current);
    }
    sections
        .into_iter()
        .filter_map(|patch| {
            let old_path = patch
                .lines()
                .find_map(|line| {
                    line.strip_prefix("rename from ")
                        .and_then(|path| patch_path(path, None))
                })
                .or_else(|| {
                    patch.lines().find_map(|line| {
                        line.strip_prefix("--- ")
                            .and_then(|path| patch_path(path, Some(OLD_PREFIX)))
                    })
                });
            let new_path = patch
                .lines()
                .find_map(|line| {
                    line.strip_prefix("rename to ")
                        .and_then(|path| patch_path(path, None))
                })
                .or_else(|| {
                    patch.lines().find_map(|line| {
                        line.strip_prefix("+++ ")
                            .and_then(|path| patch_path(path, Some(NEW_PREFIX)))
                    })
                });
            let path = new_path.as_deref().or(old_path.as_deref())?;
            let cwd_path = path.strip_prefix(repo_prefix).unwrap_or(path);
            Some(ParsedFileChange {
                change: FileChange {
                    path: cwd.join(cwd_path).to_string_lossy().to_string(),
                    kind: if old_path.is_none() {
                        FileChangeKind::Create
                    } else if new_path.is_none() {
                        FileChangeKind::Delete
                    } else if patch.lines().any(|line| line.starts_with("rename to ")) {
                        FileChangeKind::Rename
                    } else {
                        FileChangeKind::Modify
                    },
                    diff: Some(patch),
                },
                old_path,
                new_path,
            })
        })
        .collect()
}

fn repo_prefix(cwd: &Path) -> String {
    git_raw(cwd, &["rev-parse".into(), "--show-prefix".into()])
        .ok()
        .and_then(|out| String::from_utf8(out).ok())
        .map(|prefix| prefix.trim().to_string())
        .unwrap_or_default()
}

fn repo_root_path(path: &str, prefix: &str) -> String {
    if prefix.is_empty() || path.starts_with(prefix) {
        path.to_string()
    } else {
        format!("{prefix}{path}")
    }
}

fn read_disk_text(path: &Path) -> Option<String> {
    String::from_utf8(crate::user_files::read_bounded(path, MAX_FILE_TEXT_BYTES).ok()?).ok()
}

fn read_git_text(cwd: &Path, revision: &str, path: &str) -> Option<String> {
    let args = vec!["show".into(), format!("{revision}:{path}")];
    let output = git_output(cwd, &args).ok()?;
    if !output.status.success() || output.stdout.len() as u64 > MAX_FILE_TEXT_BYTES {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

fn load_file_texts(
    cwd: &Path,
    scope: GitDiffScope,
    base_revision: Option<&str>,
    prefix: &str,
    parsed: &[ParsedFileChange],
) -> Vec<GitFileText> {
    parsed
        .iter()
        .map(|parsed| {
            let old_path = parsed
                .old_path
                .as_deref()
                .map(|path| repo_root_path(path, prefix));
            let new_path = parsed
                .new_path
                .as_deref()
                .map(|path| repo_root_path(path, prefix));
            match scope {
                GitDiffScope::WorkingTree => GitFileText {
                    old: old_path
                        .as_deref()
                        .and_then(|path| read_git_text(cwd, "HEAD", path)),
                    new: new_path
                        .as_deref()
                        .and_then(|_| read_disk_text(Path::new(&parsed.change.path))),
                },
                GitDiffScope::Branch => GitFileText {
                    old: base_revision.and_then(|revision| {
                        old_path
                            .as_deref()
                            .and_then(|path| read_git_text(cwd, revision, path))
                    }),
                    new: new_path
                        .as_deref()
                        .and_then(|path| read_git_text(cwd, "HEAD", path)),
                },
            }
        })
        .collect()
}

fn git_branches(cwd: &Path) -> Result<(Vec<String>, Option<String>), String> {
    let mut branches = list_git_branches(cwd)?;
    let origin_default = git_raw(
        cwd,
        &[
            "symbolic-ref".into(),
            "--quiet".into(),
            "--short".into(),
            "refs/remotes/origin/HEAD".into(),
        ],
    )
    .ok()
    .and_then(|out| String::from_utf8(out).ok())
    .map(|value| value.trim().to_string())
    .filter(|value| !value.is_empty());
    if let Some(origin) = &origin_default
        && !branches.contains(origin)
    {
        branches.push(origin.clone());
    }
    let default = origin_default
        .or_else(|| {
            ["main", "master"]
                .into_iter()
                .find(|candidate| branches.iter().any(|branch| branch == candidate))
                .map(str::to_string)
        })
        .or_else(|| branches.first().cloned());
    Ok((branches, default))
}

pub fn load_git_diff(
    cwd: &Path,
    scope: GitDiffScope,
    base: Option<&str>,
    ignore_whitespace: bool,
) -> GitDiffResult {
    let (branches, default_base) = match git_branches(cwd) {
        Ok(branches) => branches,
        Err(error) => {
            return GitDiffResult {
                error: Some(error),
                ..GitDiffResult::default()
            };
        }
    };
    let used_base = (scope == GitDiffScope::Branch).then(|| {
        base.map(str::to_owned)
            .or(default_base)
            .unwrap_or_else(|| "HEAD".into())
    });
    let err = |error| GitDiffResult {
        error: Some(error),
        branches: branches.clone(),
        base: used_base.clone(),
        ..GitDiffResult::default()
    };
    let mut base_revision = None;
    let args = match &used_base {
        None => diff_args("HEAD".into(), ignore_whitespace),
        Some(base) => {
            let merge_base = match git_raw(cwd, &["merge-base".into(), base.clone(), "HEAD".into()])
            {
                Ok(out) => String::from_utf8_lossy(&out).trim().to_string(),
                Err(error) => return err(error),
            };
            let args = diff_args(format!("{merge_base}...HEAD"), ignore_whitespace);
            base_revision = Some(merge_base);
            args
        }
    };
    let stdout = match git_raw(cwd, &args) {
        Ok(stdout) => stdout,
        Err(error) => return err(error),
    };
    let mut raw = Vec::new();
    let mut truncated = false;
    append_capped(&mut raw, &stdout, &mut truncated);
    if scope == GitDiffScope::WorkingTree && !truncated {
        let untracked_args: Vec<String> = vec![
            "ls-files".into(),
            "--others".into(),
            "--exclude-standard".into(),
            "-z".into(),
        ];
        if let Ok(untracked) = git_output(cwd, &untracked_args)
            && untracked.status.success()
        {
            for path in untracked
                .stdout
                .split(|byte| *byte == 0)
                .filter(|p| !p.is_empty())
            {
                let path = String::from_utf8_lossy(path).to_string();
                let mut args = patch_command();
                args.extend(["--no-index".into(), "/dev/null".into(), path]);
                if let Ok(output) = git_output(cwd, &args)
                    && (output.status.success() || output.status.code() == Some(1))
                {
                    append_capped(&mut raw, &output.stdout, &mut truncated);
                }
                if truncated {
                    break;
                }
            }
        }
    }
    let raw = String::from_utf8_lossy(&raw);
    let prefix = repo_prefix(cwd);
    let parsed = split_git_patch(&raw, cwd, &prefix);
    let texts = load_file_texts(cwd, scope, base_revision.as_deref(), &prefix, &parsed);
    let changes = parsed.into_iter().map(|parsed| parsed.change).collect();
    GitDiffResult {
        changes,
        texts,
        truncated,
        error: None,
        branches,
        base: used_base,
    }
}

pub fn read_git_branch(cwd: &Path) -> Option<String> {
    let git = cwd.ancestors().find_map(|root| {
        let path = root.join(".git");
        if path.is_dir() {
            return Some(path);
        }
        let file = std::fs::read_to_string(path).ok()?;
        let directory = file.trim().strip_prefix("gitdir: ")?;
        Some(root.join(directory))
    })?;
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    let head = head.trim();
    if let Some(reference) = head.strip_prefix("ref: ") {
        let name = reference.strip_prefix("refs/heads/").unwrap_or(reference);
        (!name.is_empty()).then(|| name.to_string())
    } else if !head.is_empty() {
        Some(head.chars().take(7).collect())
    } else {
        None
    }
}

fn parse_branch_list(output: &str) -> Vec<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn list_git_branches(cwd: &Path) -> Result<Vec<String>, String> {
    let stdout = git_raw(
        cwd,
        &[
            "for-each-ref".into(),
            "--format=%(refname:short)".into(),
            "refs/heads".into(),
        ],
    )?;
    Ok(parse_branch_list(&String::from_utf8_lossy(&stdout)))
}

#[derive(Debug, PartialEq, Eq)]
pub enum CheckoutError {
    Dirty,
    Git(String),
}

pub fn checkout_if_clean(cwd: &Path, branch: &str) -> Result<(), CheckoutError> {
    if !run_git(cwd, &["status", "--porcelain"])
        .map_err(CheckoutError::Git)?
        .is_empty()
    {
        return Err(CheckoutError::Dirty);
    }
    run_git(cwd, &["checkout", branch]).map_err(CheckoutError::Git)?;
    Ok(())
}

pub fn run_git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    run_git_os(cwd, args)
}

#[derive(Debug, PartialEq, Eq)]
pub enum CloneOutcome {
    Cloned,
    Stopped,
    Failed(String),
}

#[derive(Default)]
struct GitScreen {
    lines: Vec<String>,
    current: Vec<u8>,
}

impl GitScreen {
    fn hear(&mut self, bytes: &[u8]) -> Option<String> {
        let mut latest = None;
        for &byte in bytes {
            if !matches!(byte, b'\r' | b'\n') {
                self.current.push(byte);
                continue;
            }
            let line = self.take_line();
            if line.is_empty() {
                continue;
            }
            if byte == b'\n' {
                self.lines.push(line.clone());
            }
            latest = Some(line);
        }
        latest
    }

    fn take_line(&mut self) -> String {
        let line = std::mem::take(&mut self.current);
        String::from_utf8_lossy(&line).trim().to_owned()
    }

    fn text(mut self) -> String {
        let last = self.take_line();
        self.lines
            .extend(Some(last).filter(|line| !line.is_empty()));
        self.lines.join("\n")
    }
}

pub fn clone_repository(
    url: &str,
    root: &Path,
    stop: &smol::channel::Receiver<()>,
    mut progress: impl FnMut(String),
) -> CloneOutcome {
    let failed = |error: std::io::Error| CloneOutcome::Failed(error.to_string());
    let parent = root.parent().unwrap_or(root);
    if let Err(error) = std::fs::create_dir_all(parent) {
        return failed(error);
    }
    let created = match std::fs::create_dir(root) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(error) => return failed(error),
    };
    let mut command = git_command(parent);
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "force")
        .args(["clone", "--progress", "--", url])
        .arg(root);
    let mut screen = GitScreen::default();
    let run = smol::block_on(agent::tree_stderr(command, stop, |bytes| {
        if let Some(line) = screen.hear(bytes) {
            progress(line);
        }
    }));
    let outcome = match run {
        Ok(Some(status)) if status.success() => CloneOutcome::Cloned,
        Ok(Some(status)) => CloneOutcome::Failed(match screen.text() {
            text if text.is_empty() => format!("git clone: {status}"),
            text => text,
        }),
        Ok(None) => CloneOutcome::Stopped,
        Err(error) => failed(error),
    };
    if created
        && outcome != CloneOutcome::Cloned
        && let Err(error) = std::fs::remove_dir_all(root)
    {
        log::warn!("could not remove {}: {error}", root.display());
    }
    outcome
}

pub(crate) fn is_git_repo(cwd: &Path) -> Result<bool, String> {
    let args = ["rev-parse", "--is-inside-work-tree"];
    let out = git_command(cwd)
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .map_err(|e| format!("git {}: {e}", args.join(" ")))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim() == "true")
    } else if stderr.contains("not a git repository") {
        Ok(false)
    } else {
        Err(format!("git {} failed: {}", args.join(" "), stderr.trim()))
    }
}

pub fn read_status(cwd: &Path) -> Result<GitStatus, String> {
    if !is_git_repo(cwd)? {
        return Ok(GitStatus::default());
    }
    let porcelain = run_git(
        cwd,
        &[
            "-c",
            "status.relativePaths=false",
            "status",
            "--porcelain=2",
            "--branch",
            "-z",
        ],
    )?;
    let numstat = read_numstat(cwd)?;
    let checkout = crate::forge::Checkout::new(cwd);
    let has_origin_remote = checkout.remotes().iter().any(|(name, _)| name == "origin");
    let default_branch = run_git(cwd, &["symbolic-ref", "refs/remotes/origin/HEAD"])
        .ok()
        .map(|value| {
            value
                .trim()
                .trim_start_matches("refs/remotes/origin/")
                .to_string()
        })
        .filter(|value| !value.is_empty());
    let mut status = parse_status(
        &porcelain,
        &numstat,
        default_branch.as_deref(),
        has_origin_remote,
    );
    status.github_repository =
        crate::github::repository::resolve(&checkout, &[], |key| std::env::var(key).ok())
            .map(|repository| format!("{}/{}", repository.owner, repository.name));
    Ok(status)
}

fn read_numstat(cwd: &Path) -> Result<Vec<(String, u32, u32)>, String> {
    let mut out = Vec::new();
    for args in [
        ["diff", "--numstat", "--no-relative", "-z"].as_slice(),
        ["diff", "--cached", "--numstat", "--no-relative", "-z"].as_slice(),
    ] {
        parse_numstat(&run_git(cwd, args)?, &mut out);
    }
    Ok(out)
}

fn parse_numstat(text: &str, out: &mut Vec<(String, u32, u32)>) {
    let mut fields = text.split('\0');
    while let Some(field) = fields.next() {
        let mut columns = field.splitn(3, '\t');
        let (Some(insertions), Some(deletions), Some(path)) =
            (columns.next(), columns.next(), columns.next())
        else {
            continue;
        };
        let path = if path.is_empty() {
            fields.nth(1)
        } else {
            Some(path)
        };
        let Some(path) = path else {
            break;
        };
        let (Ok(insertions), Ok(deletions)) = (insertions.parse(), deletions.parse()) else {
            continue;
        };
        out.push((path.to_string(), insertions, deletions));
    }
}

pub fn commit_diff_context(
    cwd: &Path,
    included: Option<&[String]>,
) -> Result<(String, String), String> {
    let has_head = run_git(cwd, &["rev-parse", "--verify", "HEAD"]).is_ok();
    let pathspec = match included {
        Some(paths) if !paths.is_empty() => {
            let mut values = vec!["--".to_string()];
            values.extend(status_pathspecs(paths));
            values
        }
        _ => Vec::new(),
    };
    let pathspec: Vec<&str> = pathspec.iter().map(String::as_str).collect();
    let mut stat_args = vec!["diff", "--stat"];
    let mut patch_args = vec!["diff", "--no-ext-diff", "--patch", "--minimal"];
    if has_head {
        stat_args.push("HEAD");
        patch_args.push("HEAD");
    }
    stat_args.extend_from_slice(&pathspec);
    patch_args.extend_from_slice(&pathspec);
    let mut stat = run_git(cwd, &stat_args)?;
    if stat.trim().is_empty() {
        stat = run_git(cwd, &["status", "--short"])?;
    }
    let patch = run_git(cwd, &patch_args)?;
    Ok((stat, patch))
}

pub fn run_claude_headless(
    binary: Option<&Path>,
    cwd: &Path,
    prompt: &str,
) -> Result<String, String> {
    let bin = binary
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "claude".to_string());
    let out = crate::process::command(&bin)
        .arg("-p")
        .arg(prompt)
        .current_dir(cwd)
        .output()
        .map_err(|e| format!("failed to run {bin}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{bin} -p failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn perform_action(
    cwd: &Path,
    action: GitAction,
    message: Option<&str>,
    included: Option<&[String]>,
    feature_branch: Option<&str>,
    current_branch: Option<&str>,
) -> Result<String, String> {
    match action {
        GitAction::InitializeGit => Ok(run_git(cwd, &["init"])?.trim().to_string()),
        GitAction::Commit | GitAction::CommitPush => {
            if let Some(branch) = feature_branch {
                run_git(cwd, &["checkout", "-b", branch])?;
            }
            stage_for_commit(cwd, included)?;
            let message = message.unwrap_or("").trim();
            if message.is_empty() {
                return Err("empty commit message".to_string());
            }
            let mut transcript = run_git(cwd, &["commit", "-m", message])?.trim().to_string();
            if action == GitAction::CommitPush {
                let push = run_git(cwd, &["push"])?;
                transcript.push('\n');
                transcript.push_str(push.trim());
            }
            Ok(transcript)
        }
        GitAction::Push => Ok(run_git(cwd, &["push"])?.trim().to_string()),
        GitAction::Pull => Ok(run_git(cwd, &["pull", "--ff-only"])?.trim().to_string()),
        GitAction::PublishBranch => {
            let branch = feature_branch
                .or(current_branch)
                .ok_or_else(|| "no current branch to publish".to_string())?;
            Ok(run_git(cwd, &["push", "-u", "origin", branch])?
                .trim()
                .to_string())
        }
    }
}

pub fn stage_for_commit(cwd: &Path, included: Option<&[String]>) -> Result<(), String> {
    match included {
        Some(paths) if !paths.is_empty() => {
            run_git(cwd, &["reset", "-q"])?;
            let pathspecs = status_pathspecs(paths);
            let mut args = vec!["add", "-A", "--"];
            args.extend(pathspecs.iter().map(String::as_str));
            run_git(cwd, &args).map(|_| ())
        }
        _ => run_git(cwd, &["add", "-A"]).map(|_| ()),
    }
}

fn status_pathspecs(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .map(|path| format!(":(top,literal){path}"))
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::PathBuf;
    use tcode_core::git::GitFileEntry;

    pub(crate) fn run(root: &Path, args: &[&str]) {
        let output = crate::process::command("git")
            .args(args)
            .current_dir(root)
            .env("GIT_AUTHOR_NAME", "tcode")
            .env("GIT_AUTHOR_EMAIL", "tcode@localhost")
            .env("GIT_COMMITTER_NAME", "tcode")
            .env("GIT_COMMITTER_EMAIL", "tcode@localhost")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }

    pub(crate) fn scratch_repo(prefix: &str) -> (PathBuf, PathBuf) {
        let temp = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        let root = temp.join("repo");
        std::fs::create_dir_all(&root).unwrap();
        run(&root, &["-c", "init.templateDir=", "init", "-b", "main"]);
        run(&root, &["config", "commit.gpgSign", "false"]);
        run(
            &root,
            &[
                "config",
                "core.hooksPath",
                temp.join("no-hooks").to_str().unwrap(),
            ],
        );
        run(&root, &["config", "core.autocrlf", "false"]);
        run(&root, &["config", "user.name", "tcode"]);
        run(&root, &["config", "user.email", "tcode@localhost"]);
        std::fs::write(root.join("tracked.txt"), "initial\n").unwrap();
        run(&root, &["add", "tracked.txt"]);
        run(&root, &["commit", "-m", "initial"]);
        (temp, root)
    }

    #[test]
    fn working_tree_and_branch_diff_round_trip() {
        let (temp, root) = scratch_repo("tcode-diff-scope");
        let git = |args: &[&str]| run(&root, args);
        let base = "main";
        git(&["config", "diff.mnemonicPrefix", "true"]);
        git(&["config", "diff.external", "echo"]);
        git(&["checkout", "-b", "feature"]);
        std::fs::write(root.join("tracked.txt"), "after\n").unwrap();
        std::fs::write(root.join("untracked.txt"), "new\n").unwrap();

        let working = load_git_diff(&root, GitDiffScope::WorkingTree, None, false);
        assert!(working.error.is_none());
        assert_eq!(working.changes.len(), 2);
        assert_eq!(working.texts.len(), working.changes.len());
        let tracked_index = working
            .changes
            .iter()
            .position(|change| Path::new(&change.path).ends_with("tracked.txt"))
            .unwrap();
        assert_eq!(
            working.texts[tracked_index].old.as_deref(),
            Some("initial\n")
        );
        assert_eq!(working.texts[tracked_index].new.as_deref(), Some("after\n"));
        let untracked_index = working
            .changes
            .iter()
            .position(|change| change.path.ends_with("untracked.txt"))
            .unwrap();
        assert_eq!(
            working.changes[untracked_index].kind,
            FileChangeKind::Create
        );
        assert!(working.texts[untracked_index].old.is_none());
        assert_eq!(working.texts[untracked_index].new.as_deref(), Some("new\n"));
        git(&["add", "."]);
        git(&["commit", "-m", "feature changes"]);
        let branch = load_git_diff(&root, GitDiffScope::Branch, Some(base), false);
        assert!(branch.error.is_none());
        assert_eq!(branch.changes.len(), 2);
        for (change, text) in working.changes.iter().zip(&working.texts) {
            let index = branch
                .changes
                .iter()
                .position(|c| c.path == change.path)
                .unwrap();
            assert_eq!(&branch.texts[index], text);
        }
        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn diff_texts_handle_created_and_deleted_files() {
        let (temp, root) = scratch_repo("tcode-diff-file-text-test");
        std::fs::remove_file(root.join("tracked.txt")).unwrap();
        std::fs::write(root.join("created file.txt"), "created\n").unwrap();

        let result = load_git_diff(&root, GitDiffScope::WorkingTree, None, false);

        assert!(result.error.is_none());
        let deleted_index = result
            .changes
            .iter()
            .position(|change| change.path.ends_with("tracked.txt"))
            .unwrap();
        assert_eq!(result.changes[deleted_index].kind, FileChangeKind::Delete);
        assert_eq!(
            result.texts[deleted_index].old.as_deref(),
            Some("initial\n")
        );
        assert!(result.texts[deleted_index].new.is_none());
        let created_index = result
            .changes
            .iter()
            .position(|change| change.path.ends_with("created file.txt"))
            .unwrap();
        assert_eq!(result.changes[created_index].kind, FileChangeKind::Create);
        assert!(result.texts[created_index].old.is_none());
        assert_eq!(
            result.texts[created_index].new.as_deref(),
            Some("created\n")
        );

        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn whitespace_only_changes_can_be_ignored() {
        let (temp, root) = scratch_repo("tcode-diff-whitespace-test");
        std::fs::write(root.join("tracked.txt"), "  initial  \n").unwrap();

        let normal = load_git_diff(&root, GitDiffScope::WorkingTree, None, false);
        let ignored = load_git_diff(&root, GitDiffScope::WorkingTree, None, true);

        assert_eq!(normal.changes.len(), 1);
        assert!(ignored.changes.is_empty());
        assert!(ignored.texts.is_empty());

        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn rename_uses_the_old_path_for_base_text() {
        let (temp, root) = scratch_repo("tcode-diff-rename-test");
        run(&root, &["mv", "tracked.txt", "renamed.txt"]);

        let result = load_git_diff(&root, GitDiffScope::WorkingTree, None, false);

        assert_eq!(result.changes.len(), 1);
        assert_eq!(result.changes[0].kind, FileChangeKind::Rename);
        assert!(result.changes[0].path.ends_with("renamed.txt"));
        assert_eq!(result.texts[0].old.as_deref(), Some("initial\n"));
        assert_eq!(result.texts[0].new.as_deref(), Some("initial\n"));

        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn diff_texts_map_subdirectory_cwd_paths_to_repo_root() {
        let (temp, root) = scratch_repo("tcode-diff-subdirectory-test");
        let subdirectory = root.join("subdirectory");
        std::fs::create_dir(&subdirectory).unwrap();
        std::fs::write(subdirectory.join("nested.txt"), "before\n").unwrap();
        run(&root, &["add", "subdirectory/nested.txt"]);
        run(&root, &["commit", "-m", "add nested file"]);
        std::fs::write(subdirectory.join("nested.txt"), "after\n").unwrap();

        let result = load_git_diff(&subdirectory, GitDiffScope::WorkingTree, None, false);

        assert_eq!(result.changes.len(), 1);
        assert_eq!(
            Path::new(&result.changes[0].path),
            subdirectory.join("nested.txt")
        );
        assert_eq!(result.texts[0].old.as_deref(), Some("before\n"));
        assert_eq!(result.texts[0].new.as_deref(), Some("after\n"));

        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn status_from_a_subdirectory_names_paths_that_commit_selects() {
        let (temp, root) = scratch_repo("tcode-status-subdirectory-test");
        let subdirectory = root.join("sub");
        std::fs::create_dir(&subdirectory).unwrap();
        std::fs::write(subdirectory.join("nested.txt"), "one\ntwo\n").unwrap();
        std::fs::write(root.join("binary.dat"), b"\0one").unwrap();
        run(&root, &["add", "."]);
        run(&root, &["commit", "-m", "files"]);
        std::fs::write(subdirectory.join("nested.txt"), "one\n2\n3\n").unwrap();
        std::fs::write(root.join("binary.dat"), b"\0two").unwrap();
        std::fs::write(subdirectory.join("é q.txt"), "a\nb\n").unwrap();
        std::fs::write(subdirectory.join("a[b].txt"), "glob\n").unwrap();
        std::fs::write(subdirectory.join("ab.txt"), "plain\n").unwrap();
        run(&root, &["add", "sub/é q.txt"]);
        run(&root, &["mv", "tracked.txt", "moved.txt"]);

        let status = read_status(&subdirectory).unwrap();

        let entry = |path: &str, insertions, deletions| GitFileEntry {
            path: path.into(),
            insertions,
            deletions,
        };
        assert_eq!(
            status.changed_files,
            [
                entry("binary.dat", 0, 0),
                entry("moved.txt", 0, 0),
                entry("sub/a[b].txt", 0, 0),
                entry("sub/ab.txt", 0, 0),
                entry("sub/nested.txt", 2, 1),
                entry("sub/é q.txt", 2, 0),
            ]
        );
        assert_eq!(status.branch.as_deref(), Some("main"));

        let included = ["sub/a[b].txt".to_string(), "sub/é q.txt".to_string()];
        perform_action(
            &subdirectory,
            GitAction::Commit,
            Some("selection"),
            Some(&included),
            None,
            Some("main"),
        )
        .unwrap();
        let remaining: Vec<String> = read_status(&subdirectory)
            .unwrap()
            .changed_files
            .into_iter()
            .map(|file| file.path)
            .collect();
        assert_eq!(
            remaining,
            [
                "binary.dat",
                "moved.txt",
                "sub/ab.txt",
                "sub/nested.txt",
                "tracked.txt"
            ]
        );

        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn status_tracks_the_upstream_and_the_branch_origin_head_names() {
        let (temp, root) = scratch_repo("tcode-status-upstream-test");
        let remote = temp.join("remote.git");
        run(
            &temp,
            &["init", "--bare", "-b", "main", remote.to_str().unwrap()],
        );
        run(
            &root,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        run(&root, &["push", "-u", "origin", "main"]);
        std::fs::write(root.join("tracked.txt"), "ahead\n").unwrap();
        run(&root, &["commit", "-am", "ahead"]);

        let status = read_status(&root).unwrap();
        assert!(status.has_origin_remote && status.has_upstream);
        assert_eq!((status.ahead, status.behind), (1, 0));
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert!(!status.is_default_branch);

        run(&root, &["remote", "set-head", "origin", "main"]);
        assert!(read_status(&root).unwrap().is_default_branch);
        run(&root, &["checkout", "-b", "feature"]);
        assert!(!read_status(&root).unwrap().is_default_branch);

        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn a_branch_diff_defaults_to_the_base_origin_head_names() {
        let (temp, root) = scratch_repo("tcode-diff-default-base-test");
        let remote = temp.join("remote.git");
        run(
            &temp,
            &["init", "--bare", "-b", "main", remote.to_str().unwrap()],
        );
        run(
            &root,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        run(&root, &["checkout", "-b", "develop"]);
        run(&root, &["push", "-u", "origin", "main", "develop"]);
        run(&root, &["remote", "set-head", "origin", "develop"]);
        run(&root, &["checkout", "-b", "feature"]);

        let diff = load_git_diff(&root, GitDiffScope::Branch, None, false);
        assert_eq!(diff.error, None);
        assert_eq!(diff.base.as_deref(), Some("origin/develop"));
        let asked = load_git_diff(&root, GitDiffScope::Branch, Some("main"), false);
        assert_eq!(asked.base.as_deref(), Some("main"));

        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn no_repository_is_told_apart_from_git_failing_to_run() {
        let temp = std::env::temp_dir().join(format!("tcode-no-repo-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp).unwrap();
        assert_eq!(read_status(&temp), Ok(GitStatus::default()));
        assert!(read_status(&temp.join("gone")).is_err());
        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn a_status_git_cannot_read_is_its_error() {
        let (temp, root) = scratch_repo("tcode-status-unreadable-test");
        std::fs::write(root.join("tracked.txt"), "changed\n").unwrap();
        std::fs::write(root.join(".git/index"), b"not an index").unwrap();

        assert!(read_status(&root).is_err());
        assert!(commit_diff_context(&root, None).is_err());

        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn checkout_preserves_dirty_worktree_then_switches_once_clean() {
        let (temp, root) = scratch_repo("tcode-checkout-dirty-test");
        run(&root, &["branch", "feature/x"]);
        std::fs::write(root.join("tracked.txt"), "dirty\n").unwrap();

        assert_eq!(
            checkout_if_clean(&root, "feature/x"),
            Err(CheckoutError::Dirty)
        );
        assert_eq!(read_git_branch(&root), Some("main".into()));
        assert_eq!(
            std::fs::read_to_string(root.join("tracked.txt")).unwrap(),
            "dirty\n"
        );
        assert!(
            list_git_branches(&root)
                .unwrap()
                .iter()
                .any(|b| b == "feature/x")
        );
        run(&root, &["checkout", "--", "tracked.txt"]);
        assert_eq!(checkout_if_clean(&root, "feature/x"), Ok(()));
        assert_eq!(read_git_branch(&root), Some("feature/x".into()));

        let commit = crate::process::command("git")
            .args(["rev-parse", "--short=7", "HEAD"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(commit.status.success());
        let expected = String::from_utf8(commit.stdout).unwrap().trim().to_string();
        run(&root, &["checkout", "--detach"]);
        assert_eq!(read_git_branch(&root), Some(expected));
        let uninitialized = temp.join("uninitialized");
        std::fs::create_dir_all(&uninitialized).unwrap();
        assert_eq!(read_git_branch(&uninitialized), None);
        std::fs::create_dir(uninitialized.join(".git")).unwrap();
        assert_eq!(read_git_branch(&uninitialized), None);

        let _ = std::fs::remove_dir_all(temp);
    }
}

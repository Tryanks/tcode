use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sha2::{Digest as _, Sha256};

use crate::git::run_git;
use crate::store::SessionStore;

const REPOSITORY_NAME_CHARS: usize = 24;
const BRANCH_PREFIX: &str = "tcode/";
const ORPHAN_MIN_AGE: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeSeedSummary {
    pub manifest_found: bool,
    pub copied_files: usize,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionedWorktree {
    pub path: PathBuf,
    pub branch: String,
    pub base: String,
    pub seed_summary: WorktreeSeedSummary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvisionError {
    NotRepositoryRoot { path: PathBuf },
    Git(String),
}

impl std::fmt::Display for ProvisionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRepositoryRoot { path } => {
                write!(formatter, "{} is not a Git repository root", path.display())
            }
            Self::Git(error) => formatter.write_str(error),
        }
    }
}

impl std::error::Error for ProvisionError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeError(String);

impl std::fmt::Display for WorktreeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for WorktreeError {}

impl From<WorktreeError> for ProvisionError {
    fn from(error: WorktreeError) -> Self {
        Self::Git(error.0)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CleanupSummary {
    pub removed: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeBackOutcome {
    FastForward,
    MergeCommit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeBackError {
    WorktreeMissing,
    DirtyWorktree,
    DestinationDetached,
    DirtyDestination,
    DivergedConflict,
    Git(String),
}

impl std::fmt::Display for MergeBackError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WorktreeMissing => formatter.write_str("worktree is missing"),
            Self::DirtyWorktree => formatter.write_str("worktree has uncommitted changes"),
            Self::DestinationDetached => formatter.write_str("destination is not on a branch"),
            Self::DirtyDestination => formatter.write_str("destination has uncommitted changes"),
            Self::DivergedConflict => formatter.write_str("branches diverged and conflict"),
            Self::Git(error) => formatter.write_str(error),
        }
    }
}

impl std::error::Error for MergeBackError {}

pub fn provision(
    checkout: &Path,
    name: &str,
    base: Option<&str>,
    data_dir: &Path,
) -> Result<ProvisionedWorktree, ProvisionError> {
    let checkout = checkout
        .canonicalize()
        .map_err(|error| ProvisionError::Git(error.to_string()))?;
    let top_level = run_git(&checkout, &["rev-parse", "--show-toplevel"])
        .map(|path| PathBuf::from(path.trim()))
        .and_then(|path| {
            path.canonicalize()
                .map_err(|error| format!("cannot resolve repository root: {error}"))
        });
    if top_level.as_ref() != Ok(&checkout) {
        return Err(ProvisionError::NotRepositoryRoot { path: checkout });
    }
    let base = match base {
        Some(base) => base.to_string(),
        None => run_git(&checkout, &["symbolic-ref", "--quiet", "--short", "HEAD"])
            .or_else(|_| run_git(&checkout, &["rev-parse", "HEAD"]))
            .map_err(ProvisionError::Git)?
            .trim()
            .to_string(),
    };
    let bucket = worktrees_root(data_dir).join(repository_key(&checkout)?);
    provision_at(&checkout, &path_safe(name), &base, &bucket).map_err(Into::into)
}

pub fn worktree_path(
    checkout: &Path,
    name: &str,
    data_dir: &Path,
) -> Result<PathBuf, ProvisionError> {
    Ok(worktrees_root(data_dir)
        .join(repository_key(checkout)?)
        .join(path_safe(name)))
}

fn repository_key(checkout: &Path) -> Result<String, WorktreeError> {
    Ok(worktree_bucket(&common_git_dir(checkout)?))
}

fn common_git_dir(checkout: &Path) -> Result<PathBuf, WorktreeError> {
    let common = wt_git(checkout, &["rev-parse", "--git-common-dir"])?;
    checkout
        .join(common.trim())
        .canonicalize()
        .map_err(|e| WorktreeError(format!("cannot resolve the Git directory: {e}")))
}

pub(crate) fn worktree_bucket(common: &Path) -> String {
    let directory = if common.file_name().is_some_and(|name| name == ".git") {
        common.parent().and_then(Path::file_name)
    } else {
        common.file_name()
    }
    .map(|name| name.to_string_lossy())
    .unwrap_or_default();
    let directory = directory.strip_suffix(".git").unwrap_or(&directory);
    let digest = Sha256::digest(common.as_os_str().as_encoded_bytes());
    let hash: String = digest[..4]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let mut readable = path_safe(directory);
    readable.truncate(REPOSITORY_NAME_CHARS);
    format!("{}-{hash}", readable.trim_end_matches('-'))
}

fn path_safe(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let safe = safe.trim_matches('-');
    if safe.is_empty() {
        "worktree".to_string()
    } else {
        safe.to_string()
    }
}

fn provision_at(
    root: &Path,
    name: &str,
    base: &str,
    worktrees_root: &Path,
) -> Result<ProvisionedWorktree, WorktreeError> {
    let path = worktrees_root.join(name);
    let requested_branch = format!("{BRANCH_PREFIX}{name}");
    let seed_plan = read_seed_plan(root)?;
    std::fs::create_dir_all(worktrees_root).map_err(io_error)?;
    let branch = available_branch(root, &requested_branch)?;
    if let Err(error) = wt_git(
        root,
        &[
            "worktree",
            "add",
            "-b",
            &branch,
            &path.to_string_lossy(),
            base,
        ],
    ) {
        delete_branch_without_own_commits(root, &branch);
        return Err(error);
    }

    let seed_summary = match seed(&path, seed_plan) {
        Ok(summary) => summary,
        Err(error) => {
            if let Err(cleanup_error) = remove(root, &path) {
                log::warn!(
                    "failed to remove worktree after seeding failed at {}: {cleanup_error}",
                    path.display()
                );
            }
            return Err(error);
        }
    };
    Ok(ProvisionedWorktree {
        path,
        branch,
        base: base.to_string(),
        seed_summary,
    })
}

fn available_branch(root: &Path, requested: &str) -> Result<String, WorktreeError> {
    for suffix in 1_u64.. {
        let candidate = if suffix == 1 {
            requested.to_string()
        } else {
            format!("{requested}-{suffix}")
        };
        let status = crate::git::git_command(root)
            .args([
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{candidate}"),
            ])
            .status()
            .map_err(io_error)?;
        if !status.success() {
            return Ok(candidate);
        }
    }
    unreachable!("the branch suffix space cannot be exhausted in practice")
}

#[derive(Debug)]
struct RegisteredWorktree {
    path: PathBuf,
    branch: Option<String>,
    locked: bool,
}

fn wt_git<S: AsRef<std::ffi::OsStr>>(root: &Path, args: &[S]) -> Result<String, WorktreeError> {
    crate::git::run_git_os(root, args).map_err(WorktreeError)
}

fn path_err(what: &str, path: &Path, err: impl std::fmt::Display) -> WorktreeError {
    WorktreeError(format!("cannot {what} {}: {err}", path.display()))
}

fn registered_worktrees(root: &Path) -> Result<Vec<RegisteredWorktree>, WorktreeError> {
    let stdout = wt_git(root, &["worktree", "list", "--porcelain"])?;
    let mut worktrees: Vec<RegisteredWorktree> = Vec::new();
    for line in stdout.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            worktrees.push(RegisteredWorktree {
                path: PathBuf::from(path),
                branch: None,
                locked: false,
            });
        } else if let Some(branch) = line.strip_prefix("branch refs/heads/")
            && let Some(worktree) = worktrees.last_mut()
        {
            worktree.branch = Some(branch.to_string());
        } else if (line == "locked" || line.starts_with("locked "))
            && let Some(worktree) = worktrees.last_mut()
        {
            worktree.locked = true;
        }
    }
    Ok(worktrees)
}

fn registered_worktree(
    root: &Path,
    path: &Path,
) -> Result<Option<RegisteredWorktree>, WorktreeError> {
    Ok(registered_worktrees(root)?
        .into_iter()
        .find(|registered| same_path(&registered.path, path)))
}

pub fn within_repository_worktree(root: &Path, dir: &Path) -> bool {
    let Ok(dir) = dir.canonicalize() else {
        return false;
    };
    let Ok(prefix) = run_git(root, &["rev-parse", "--show-prefix"]) else {
        return false;
    };
    let prefix = prefix.trim();
    registered_worktrees(root).is_ok_and(|worktrees| {
        worktrees.iter().any(|worktree| {
            worktree
                .path
                .canonicalize()
                .is_ok_and(|path| dir.starts_with(path.join(prefix)))
        })
    })
}

fn same_path(left: &Path, right: &Path) -> bool {
    fn resolved(path: &Path) -> Option<PathBuf> {
        path.canonicalize().ok().or_else(|| {
            let parent = path.parent()?.canonicalize().ok()?;
            Some(parent.join(path.file_name()?))
        })
    }
    left == right
        || matches!((resolved(left), resolved(right)), (Some(left), Some(right)) if left == right)
}

pub fn repair(root: &Path, worktrees: &[PathBuf]) -> Result<(), WorktreeError> {
    if worktrees.is_empty() {
        return Ok(());
    }
    let mut args = vec![
        std::ffi::OsString::from("worktree"),
        std::ffi::OsString::from("repair"),
    ];
    args.extend(worktrees.iter().map(|p| p.as_os_str().to_owned()));
    wt_git(root, &args).map(drop)
}

fn prune(root: &Path) -> Result<(), WorktreeError> {
    wt_git(root, &["worktree", "prune"]).map(drop)
}

pub fn remove(root: &Path, worktree: &Path) -> Result<(), WorktreeError> {
    let registered = registered_worktree(root, worktree)?;
    if worktree.exists() {
        let path = registered
            .as_ref()
            .map_or(worktree, |registered| registered.path.as_path());
        remove_registered(root, path, true)?;
    } else {
        prune(root)?;
    }
    if let Some(branch) = registered.and_then(|registered| registered.branch) {
        delete_branch_without_own_commits(root, &branch);
    }
    Ok(())
}

pub struct ChildWorktree {
    pub id: String,
    pub path: PathBuf,
    pub info: tcode_core::project::WorktreeInfo,
    pub data_dir: PathBuf,
}

impl ChildWorktree {
    pub fn release(&self, users: &HashSet<PathBuf>) -> Result<(), WorktreeError> {
        let root = &self.info.root_project_path;
        if self
            .path
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            && registered_worktree(root, &self.path)?.is_none()
        {
            return Ok(());
        }
        self.check(users)?;
        let head = wt_git(&self.path, &["rev-parse", "HEAD"])?;
        let link = std::fs::read(self.path.join(".git")).map_err(io_error)?;
        if let Err(error) = remove_registered(root, &self.path, false) {
            if registered_worktree(root, &self.path)?.is_some() {
                return Err(error);
            }
            if self.path.try_exists().map_err(io_error)? {
                self.recover_partial_removal(head.trim(), &link)
                    .map_err(|e| WorktreeError(format!("{error}. Cannot restore checkout: {e}")))?;
                return Err(error);
            }
        }
        delete_branch_without_own_commits(root, &self.info.branch);
        Ok(())
    }

    fn recover_partial_removal(&self, head: &str, link: &[u8]) -> Result<(), WorktreeError> {
        let root = &self.info.root_project_path;
        let path = &self.path;
        self.dedicated_path(&common_git_dir(root)?)?;
        let marker = path.join(".git");
        match marker.symlink_metadata() {
            Ok(m) if m.is_file() && std::fs::read(&marker).map_err(io_error)? == link => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(WorktreeError("the checkout changed during removal".into())),
        }
        let temporary = path.with_file_name(uuid::Uuid::new_v4().to_string());
        wt_git(
            root,
            &[
                "worktree",
                "add",
                "--detach",
                "--no-checkout",
                &temporary.to_string_lossy(),
                head,
            ],
        )?;
        let generated = temporary.join(".git");
        if let Err(error) = std::fs::rename(&generated, &marker) {
            std::fs::remove_file(&generated).map_err(io_error)?;
            std::fs::remove_dir(&temporary).map_err(io_error)?;
            remove_registered(root, &temporary, false)?;
            return Err(path_err("restore", &marker, error));
        }
        std::fs::remove_dir(&temporary).map_err(io_error)?;
        repair(root, std::slice::from_ref(path))?;
        wt_git(path, &["read-tree", "HEAD"])?;
        wt_git(path, &["checkout-index", "--all", "--quiet"])
            .map(drop)
            .or_else(|_| check_release_files(path))
    }

    fn dedicated_path(&self, common: &Path) -> Result<PathBuf, WorktreeError> {
        let expected = worktrees_root(&self.data_dir.canonicalize().map_err(io_error)?)
            .join(worktree_bucket(common))
            .join(path_safe(&self.id));
        if !self.path.is_absolute()
            || !self.path.symlink_metadata().map_err(io_error)?.is_dir()
            || self.path.canonicalize().map_err(io_error)? != expected
        {
            return Err(WorktreeError("not this child's dedicated worktree".into()));
        }
        Ok(expected)
    }

    pub fn check(&self, users: &HashSet<PathBuf>) -> Result<(), WorktreeError> {
        let root = &self.info.root_project_path;
        let worktree = &self.path;
        let branch = &self.info.branch;
        let root = root
            .canonicalize()
            .map_err(|e| path_err("resolve", root, e))?;
        let common = common_git_dir(&root)?;
        let expected = self.dedicated_path(&common)?;
        if root == expected
            || !expected
                .join(".git")
                .symlink_metadata()
                .map_err(io_error)?
                .is_file()
        {
            return Err(WorktreeError("not this child's dedicated worktree".into()));
        }
        let trees = registered_worktrees(&root)?;
        if !trees.iter().any(|tree| same_path(&tree.path, &root)) {
            return Err(WorktreeError("the original checkout is unavailable".into()));
        }
        let linked = trees
            .iter()
            .skip(1)
            .find(|tree| same_path(&tree.path, &expected))
            .ok_or_else(|| WorktreeError("the child worktree is not registered".into()))?;
        if linked.locked {
            return Err(WorktreeError("the child worktree is locked".into()));
        }
        let admin = PathBuf::from(wt_git(worktree, &["rev-parse", "--absolute-git-dir"])?.trim())
            .canonicalize()
            .map_err(io_error)?;
        let backlink = std::fs::read_to_string(admin.join("gitdir")).map_err(io_error)?;
        if admin.parent() != Some(common.join("worktrees").as_path())
            || !same_path(&admin.join(backlink.trim_end()), &expected.join(".git"))
        {
            return Err(WorktreeError(
                "the worktree's Git registration has changed".into(),
            ));
        }
        for marker in [
            "index.lock",
            "MERGE_HEAD",
            "MERGE_AUTOSTASH",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "sequencer",
            "rebase-apply",
            "rebase-merge",
            "BISECT_START",
        ] {
            if admin.join(marker).try_exists().map_err(io_error)? {
                return Err(WorktreeError(format!("unfinished Git operation: {marker}")));
            }
        }
        if !branch.starts_with(BRANCH_PREFIX) || linked.branch.as_ref().is_some_and(|b| b != branch)
        {
            return Err(WorktreeError(
                "the child worktree has switched branches".into(),
            ));
        }
        if wt_git(
            worktree,
            &[
                "for-each-ref",
                "--contains=HEAD",
                "--count=1",
                "refs/heads/",
            ],
        )?
        .is_empty()
        {
            return Err(WorktreeError("no local branch retains HEAD".into()));
        }
        check_release_files(worktree)?;
        for path in users {
            let resolved = match path.canonicalize() {
                Ok(resolved) => resolved,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => return Err(path_err("verify usage of", path, err)),
            };
            if resolved.starts_with(&expected) {
                return Err(WorktreeError(
                    "a thread, project or terminal uses this worktree".into(),
                ));
            }
        }
        Ok(())
    }
}

fn check_release_files(worktree: &Path) -> Result<(), WorktreeError> {
    if wt_git(worktree, &["ls-files", "-v", "-z"])?
        .split_terminator('\0')
        .any(|entry| !entry.starts_with("H "))
    {
        return Err(WorktreeError(
            "cannot verify all tracked files in this worktree".into(),
        ));
    }
    let status = crate::git::git_command(worktree)
        .args([
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ])
        .output()
        .map_err(io_error)?;
    if !status.status.success() || !status.stderr.is_empty() {
        return Err(WorktreeError(format!(
            "cannot verify the worktree contents ({}): {}",
            status.status,
            String::from_utf8_lossy(&status.stderr).trim()
        )));
    }
    if !status.stdout.is_empty() {
        return Err(WorktreeError(
            "the worktree has uncommitted changes or untracked files".into(),
        ));
    }
    Ok(())
}

fn remove_registered(root: &Path, path: &Path, force: bool) -> Result<(), WorktreeError> {
    let path = path.to_string_lossy();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&path);
    wt_git(root, &args).map(drop)
}

fn delete_branch_without_own_commits(root: &Path, branch: &str) {
    if !branch.starts_with(BRANCH_PREFIX) || branch.contains(['*', '?', '[', '\\']) {
        return;
    }
    let tip = format!("refs/heads/{branch}");
    let exclude = format!("--exclude={branch}");
    let own = run_git(
        root,
        &[
            "rev-list",
            "--max-count=1",
            &tip,
            "--not",
            "--tags",
            "--remotes",
            &exclude,
            "--branches",
        ],
    );
    match own {
        Ok(own) if own.trim().is_empty() => {
            if let Err(error) = run_git(root, &["branch", "-D", branch]) {
                log::warn!("keeping branch {branch}: {error}");
            }
        }
        Ok(_) => log::info!("keeping branch {branch}: it has commits of its own"),
        Err(error) => log::warn!("keeping branch {branch}: {error}"),
    }
}

pub fn merge_back(
    destination: &Path,
    worktree: &Path,
    branch: &str,
) -> Result<MergeBackOutcome, MergeBackError> {
    if !worktree.is_dir() {
        return Err(MergeBackError::WorktreeMissing);
    }
    if !tree_is_clean(worktree)? {
        return Err(MergeBackError::DirtyWorktree);
    }
    run_git(destination, &["symbolic-ref", "--quiet", "--short", "HEAD"])
        .map_err(|_| MergeBackError::DestinationDetached)?;
    if !tree_is_clean(destination)? {
        return Err(MergeBackError::DirtyDestination);
    }

    let ancestor = crate::process::command("git")
        .args(["merge-base", "--is-ancestor", "HEAD", branch])
        .current_dir(destination)
        .status()
        .map_err(|error| MergeBackError::Git(error.to_string()))?;
    if ancestor.success() {
        run_git(destination, &["merge", "--ff-only", branch]).map_err(MergeBackError::Git)?;
        return Ok(MergeBackOutcome::FastForward);
    }
    if ancestor.code() != Some(1) {
        return Err(MergeBackError::Git(
            "git merge-base --is-ancestor failed".into(),
        ));
    }

    match run_git(destination, &["merge", "--no-ff", "--no-edit", branch]) {
        Ok(_) => Ok(MergeBackOutcome::MergeCommit),
        Err(error) => {
            let conflicted = run_git(
                destination,
                &["rev-parse", "--quiet", "--verify", "MERGE_HEAD"],
            )
            .is_ok();
            if conflicted {
                run_git(destination, &["merge", "--abort"]).map_err(MergeBackError::Git)?;
                Err(MergeBackError::DivergedConflict)
            } else {
                Err(MergeBackError::Git(error))
            }
        }
    }
}

fn tree_is_clean(cwd: &Path) -> Result<bool, MergeBackError> {
    run_git(cwd, &["status", "--porcelain"])
        .map(|status| status.trim().is_empty())
        .map_err(MergeBackError::Git)
}

pub fn worktrees_root(data_dir: &Path) -> PathBuf {
    data_dir.join("worktrees")
}

pub fn cleanup_orphans(store: &SessionStore, now: SystemTime) -> std::io::Result<CleanupSummary> {
    let sessions = store.read_file()?.sessions;
    let kept = store.kept_worktrees()?;
    let known_ids = sessions.iter().map(|meta| meta.id.clone()).collect();
    let in_use: Vec<_> = sessions
        .into_iter()
        .flat_map(|meta| {
            std::iter::once(meta.cwd)
                .chain(meta.other_worktrees.into_iter().map(|owned| owned.path))
        })
        .chain(kept)
        .collect();
    let mut summary = CleanupSummary::default();
    for entry in directories(&worktrees_root(store.root())) {
        let candidates = if std::fs::symlink_metadata(entry.join(".git")).is_ok() {
            vec![entry]
        } else {
            directories(&entry)
        };
        for path in candidates {
            sweep(path, &known_ids, &in_use, now, &mut summary);
        }
    }
    Ok(summary)
}

fn directories(parent: &Path) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            log::warn!(
                "failed to scan {} for orphaned worktrees: {error}",
                parent.display()
            );
            return Vec::new();
        }
    };
    entries
        .flatten()
        .filter(|entry| {
            entry
                .file_type()
                .is_ok_and(|kind| kind.is_dir() && !kind.is_symlink())
        })
        .map(|entry| entry.path())
        .collect()
}

fn sweep(
    path: PathBuf,
    known_session_ids: &HashSet<String>,
    in_use: &[PathBuf],
    now: SystemTime,
    summary: &mut CleanupSummary,
) {
    let named_for_thread = path
        .file_name()
        .is_some_and(|name| known_session_ids.contains(name.to_string_lossy().as_ref()));
    if named_for_thread || in_use.iter().any(|used| used.starts_with(&path)) {
        return;
    }
    let mut failed = |path: PathBuf, error: String| {
        log::warn!("leaving possible orphan at {}: {error}", path.display());
        summary.failed.push((path, error));
    };
    let modified = match std::fs::metadata(&path).and_then(|metadata| metadata.modified()) {
        Ok(modified) => modified,
        Err(error) => return failed(path, error.to_string()),
    };
    if !now
        .duration_since(modified)
        .is_ok_and(|age| age > ORPHAN_MIN_AGE)
    {
        log::info!("leaving fresh possible worktree at {}", path.display());
        return;
    }
    if std::fs::symlink_metadata(path.join(".git")).is_err() {
        log::info!("leaving non-worktree directory at {}", path.display());
        return;
    }
    let registered = match registered_worktree(&path, &path) {
        Ok(Some(registered)) => registered,
        Ok(None) => {
            log::info!("leaving non-worktree directory at {}", path.display());
            return;
        }
        Err(error) => return failed(path, error.to_string()),
    };
    let main_checkout = match registered_worktrees(&path).map(|all| all.into_iter().next()) {
        Ok(Some(main)) => main.path,
        Ok(None) => return failed(path, "git lists no main checkout for it".into()),
        Err(error) => return failed(path, error.to_string()),
    };
    match tree_is_clean(&path) {
        Ok(true) => {}
        Ok(false) => {
            log::info!(
                "leaving possible orphan with uncommitted work at {}",
                path.display()
            );
            return;
        }
        Err(error) => return failed(path, error.to_string()),
    }
    match remove_registered(&main_checkout, &registered.path, false) {
        Ok(()) => {
            log::info!("removed orphaned tcode worktree {}", path.display());
            if let Some(branch) = registered.branch {
                delete_branch_without_own_commits(&main_checkout, &branch);
            }
            summary.removed.push(path);
        }
        Err(error) => failed(path, error.to_string()),
    }
}

pub fn worktree_include_files(checkout: &Path) -> Result<Vec<String>, WorktreeError> {
    read_seed_plan(checkout).map(|plan| plan.files)
}

#[derive(Debug)]
struct SeedPlan {
    manifest_found: bool,
    root: PathBuf,
    files: Vec<String>,
    unusable: Vec<String>,
}

fn read_seed_plan(root: &Path) -> Result<SeedPlan, WorktreeError> {
    let canonical_root = root
        .canonicalize()
        .map_err(|e| path_err("resolve repository root", root, e))?;
    let manifest = root.join(".worktreeinclude");
    let mut plan = SeedPlan {
        manifest_found: false,
        root: canonical_root,
        files: Vec::new(),
        unusable: Vec::new(),
    };
    let contents = match std::fs::read_to_string(&manifest) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(plan),
        Err(error) => return Err(path_err("read", &manifest, error)),
    };
    plan.manifest_found = true;
    let mut builder = ignore::gitignore::GitignoreBuilder::new(&plan.root);
    for line in contents.lines() {
        if let Err(error) = builder.add_line(None, line) {
            log::warn!("unusable .worktreeinclude pattern {line:?}: {error}");
            plan.unusable.push(line.trim().to_string());
        }
    }
    let matcher = builder
        .build()
        .map_err(|e| path_err("read", &manifest, e))?;
    if matcher.is_empty() {
        return Ok(plan);
    }
    let selected = |path: &str, dir: bool| {
        matcher
            .matched_path_or_any_parents(path.trim_end_matches('/'), dir)
            .is_ignore()
    };
    let patterns: Vec<&str> = contents
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let ignored = |paths: &[&str]| {
        let mut args = vec![
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
        ];
        args.extend_from_slice(paths);
        wt_git(root, &args)
    };
    let listed = ignored(&["--directory"])?;
    let mut directories = Vec::new();
    for path in listed.split('\0').filter(|path| !path.is_empty()) {
        if path.ends_with('/') {
            if may_hold_selected(&patterns, path) || selected(path, true) {
                directories.push(path);
            }
        } else if selected(path, false) {
            plan.files.push(path.to_string());
        }
    }
    if !directories.is_empty() {
        let mut paths = vec!["--"];
        paths.extend(directories);
        let listed = ignored(&paths)?;
        plan.files.extend(
            listed
                .split('\0')
                .filter(|path| !path.is_empty() && selected(path, false))
                .map(str::to_string),
        );
    }
    Ok(plan)
}

fn may_hold_selected(patterns: &[&str], directory: &str) -> bool {
    let is_wildcard = |c: char| matches!(c, '*' | '?' | '[');
    let components: Vec<String> = directory
        .trim_end_matches('/')
        .split('/')
        .map(str::to_lowercase)
        .collect();
    patterns.iter().any(|pattern| {
        let pattern = pattern.strip_prefix('/').unwrap_or(pattern);
        if pattern.starts_with(directory) {
            return true;
        }
        if let Some(wildcard) = pattern.find(is_wildcard)
            && wildcard > 0
            && directory.starts_with(&pattern[..wildcard])
        {
            return true;
        }
        let mut anywhere = pattern;
        while let Some(rest) = anywhere.strip_prefix("**/") {
            anywhere = rest;
        }
        if anywhere.len() == pattern.len() {
            return false;
        }
        let head = anywhere.split('/').next().unwrap_or(anywhere);
        let wildcard = head.find(is_wildcard);
        let literal = head[..wildcard.unwrap_or(head.len())]
            .replace('\\', "")
            .to_lowercase();
        !literal.is_empty()
            && match wildcard {
                None => components.contains(&literal),
                Some(_) => components
                    .iter()
                    .any(|component| component.starts_with(&literal)),
            }
    })
}

fn seed(worktree: &Path, plan: SeedPlan) -> Result<WorktreeSeedSummary, WorktreeError> {
    let canonical_worktree = worktree
        .canonicalize()
        .map_err(|e| path_err("resolve new worktree", worktree, e))?;
    let mut summary = WorktreeSeedSummary {
        manifest_found: plan.manifest_found,
        skipped: plan.unusable,
        ..WorktreeSeedSummary::default()
    };
    for path in plan.files {
        copy_seed_file(&plan.root, &canonical_worktree, &path, &mut summary)?;
    }
    Ok(summary)
}

fn copy_seed_file(
    source_root: &Path,
    destination_root: &Path,
    path: &str,
    summary: &mut WorktreeSeedSummary,
) -> Result<(), WorktreeError> {
    let source = source_root.join(path);
    let destination = destination_root.join(path);
    let metadata = std::fs::symlink_metadata(&source)
        .map_err(|e| path_err("inspect seed source", &source, e))?;
    if metadata.file_type().is_symlink() {
        summary.skipped.push(path.to_string());
        return Ok(());
    }
    let canonical_source = source
        .canonicalize()
        .map_err(|e| path_err("resolve seed source", &source, e))?;
    if !canonical_source.starts_with(source_root) {
        return Err(WorktreeError(format!(
            ".worktreeinclude path {path:?} resolves outside the repository"
        )));
    }
    if destination_has_unsafe_ancestor(destination_root, &destination)?
        || std::fs::symlink_metadata(&destination).is_ok()
    {
        summary.skipped.push(path.to_string());
        return Ok(());
    }
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(io_error)?;
    }
    std::fs::copy(&canonical_source, destination).map_err(io_error)?;
    summary.copied_files += 1;
    Ok(())
}

fn destination_has_unsafe_ancestor(
    destination_root: &Path,
    destination: &Path,
) -> Result<bool, WorktreeError> {
    let relative = destination.strip_prefix(destination_root).map_err(|_| {
        WorktreeError(format!(
            "seed destination escapes the worktree: {}",
            destination.display()
        ))
    })?;
    let mut current = destination_root.to_path_buf();
    let Some(parent) = relative.parent() else {
        return Ok(false);
    };
    for component in parent.components() {
        current.push(component);
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Ok(true);
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(io_error(error)),
        }
    }
    Ok(false)
}

fn io_error(error: std::io::Error) -> WorktreeError {
    WorktreeError(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::tests::{run, scratch_repo};

    fn provision_for_test(root: &Path, name: &str, data_dir: &Path) -> ProvisionedWorktree {
        provision(root, name, Some("main"), data_dir).unwrap()
    }

    fn has_branch(root: &Path, branch: &str) -> bool {
        run_git(
            root,
            &["show-ref", "--verify", &format!("refs/heads/{branch}")],
        )
        .is_ok()
    }

    fn commit_file(root: &Path, path: &str, contents: &str, message: &str) {
        std::fs::write(root.join(path), contents).unwrap();
        run(root, &["add", path]);
        run(root, &["commit", "-m", message]);
    }

    #[test]
    fn repair_reconnects_worktrees_after_the_repository_moves() {
        let (temp, root) = scratch_repo("tcode-worktree-repair");
        let created = provision_for_test(&root, "session", &temp);
        let moved = temp.join("moved");
        std::fs::rename(&root, &moved).unwrap();
        assert!(run_git(&created.path, &["status", "--porcelain"]).is_err());

        repair(&moved, std::slice::from_ref(&created.path)).unwrap();
        run_git(&created.path, &["status", "--porcelain"]).unwrap();
        let registered = registered_worktrees(&moved).unwrap();
        assert_eq!(registered.len(), 2);
        assert!(same_path(&registered[0].path, &moved));
        assert!(same_path(&registered[1].path, &created.path));
        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn provision_recovers_stale_paths_and_branch_collisions_and_removal_is_idempotent() {
        let (temp, root) = scratch_repo("tcode-worktree-lifecycle");
        let stale = worktrees_root(&temp)
            .join(repository_key(&root).unwrap())
            .join("session");
        std::fs::create_dir_all(&stale).unwrap();
        run(&root, &["branch", "tcode/session"]);
        let created = provision_for_test(&root, "session", &temp);
        assert_eq!(created.path, stale);
        assert_eq!(created.branch, "tcode/session-2");
        assert_eq!(created.base, "main");
        assert_eq!(created.seed_summary, WorktreeSeedSummary::default());
        assert_eq!(
            std::fs::read_to_string(created.path.join("tracked.txt")).unwrap(),
            "initial\n"
        );

        std::fs::create_dir(created.path.join("nested")).unwrap();
        std::fs::write(created.path.join("untracked.txt"), "force removal\n").unwrap();
        assert_eq!(remove(&root, &created.path.join("nested/..")), Ok(()));
        assert!(!created.path.exists());
        assert_eq!(remove(&root, &created.path), Ok(()));

        let external = provision_for_test(&root, "external", &temp);
        let _ = std::fs::remove_dir_all(&external.path);
        assert_eq!(remove(&root, &external.path), Ok(()));
        assert_eq!(remove(&root, &external.path), Ok(()));
        let _ = std::fs::remove_dir_all(temp);
    }

    fn child_checkout(root: &Path, child: &ProvisionedWorktree, temp: &Path) -> ChildWorktree {
        ChildWorktree {
            id: child.path.file_name().unwrap().to_str().unwrap().to_owned(),
            path: child.path.clone(),
            info: tcode_core::project::WorktreeInfo {
                root_project_path: root.to_owned(),
                base: child.base.clone(),
                branch: child.branch.clone(),
            },
            data_dir: temp.to_owned(),
        }
    }

    #[test]
    fn release_blocks_local_changes_but_removes_ignored_output_and_keeps_unique_commits() {
        let (temp, root) = scratch_repo("tcode-release-edits");
        commit_file(
            &root,
            ".gitignore",
            "target/\n.env*\n",
            "ignore builds and local files",
        );
        run(&root, &["config", "status.showUntrackedFiles", "no"]);
        let child = provision_for_test(&root, "dev", &temp);
        commit_file(&child.path, "change", "work\n", "child change");
        let checkout = child_checkout(&root, &child, &temp);
        std::fs::create_dir(child.path.join("target")).unwrap();
        std::fs::write(child.path.join("target/out"), "build").unwrap();
        std::fs::write(child.path.join(".env.local"), "ignored").unwrap();
        checkout.check(&HashSet::new()).unwrap();

        let tracked = child.path.join("tracked.txt");
        std::fs::write(&tracked, "local edit\n").unwrap();
        assert!(checkout.release(&HashSet::new()).is_err());
        assert_eq!(std::fs::read_to_string(&tracked).unwrap(), "local edit\n");
        run(&child.path, &["restore", "tracked.txt"]);
        let untracked = child.path.join("new.txt");
        std::fs::write(&untracked, "pending").unwrap();
        assert!(checkout.release(&HashSet::new()).is_err());
        assert_eq!(std::fs::read_to_string(&untracked).unwrap(), "pending");
        std::fs::remove_file(untracked).unwrap();
        checkout.release(&HashSet::new()).unwrap();
        assert!(!child.path.exists());
        assert_eq!(
            run_git(&root, &["show", "tcode/dev:change"]).unwrap(),
            "work\n"
        );
        let _ = std::fs::remove_dir_all(temp);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn release_can_retry_when_git_left_a_busy_file_behind() {
        let (temp, root) = scratch_repo("tcode-release-busy");
        commit_file(&root, ".gitignore", "build/\n", "ignore build");
        let child = provision_for_test(&root, "busy", &temp);
        let checkout = child_checkout(&root, &child, &temp);
        let build = child.path.join("build");
        std::fs::create_dir(&build).unwrap();
        let file = build.join("out");
        std::fs::write(&file, "in use").unwrap();
        #[cfg(unix)]
        let permissions = {
            use std::os::unix::fs::PermissionsExt;
            let original = build.metadata().unwrap().permissions();
            std::fs::set_permissions(&build, std::fs::Permissions::from_mode(0o555)).unwrap();
            if std::fs::write(build.join("probe"), "").is_ok() {
                std::fs::set_permissions(&build, original).unwrap();
                std::fs::remove_dir_all(temp).unwrap();
                return;
            }
            original
        };
        #[cfg(windows)]
        let handle = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::File::options()
                .read(true)
                .share_mode(1 | 2)
                .open(&file)
                .unwrap()
        };
        checkout.check(&HashSet::new()).unwrap();
        assert!(checkout.release(&HashSet::new()).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "in use");
        #[cfg(unix)]
        std::fs::set_permissions(&build, permissions).unwrap();
        #[cfg(windows)]
        drop(handle);
        checkout.check(&HashSet::new()).unwrap();
        let late = child.path.join("tracked.txt");
        std::fs::write(&late, "late edit").unwrap();
        assert!(checkout.release(&HashSet::new()).is_err());
        assert_eq!(std::fs::read_to_string(&late).unwrap(), "late edit");
        run(&child.path, &["restore", "tracked.txt"]);
        checkout.release(&HashSet::new()).unwrap();
        assert!(!child.path.exists());
        assert!(!has_branch(&root, &child.branch));
        checkout.release(&HashSet::new()).unwrap();
        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn release_requires_the_child_checkout_and_a_branch_retaining_its_head() {
        let (temp, root) = scratch_repo("tcode-release-owner");
        let child = provision_for_test(&root, "review", &temp);
        let mut checkout = child_checkout(&root, &child, &temp);
        checkout.id = "another".into();
        assert!(checkout.release(&HashSet::new()).is_err());
        checkout.id = "review".into();
        #[cfg(unix)]
        {
            let alias = temp.join("alias");
            std::os::unix::fs::symlink(&child.path, &alias).unwrap();
            assert!(checkout.release(&HashSet::from([alias.clone()])).is_err());
            checkout.path = alias;
            assert!(checkout.release(&HashSet::new()).is_err());
            checkout.path = child.path.clone();
        }
        run(&root, &["worktree", "lock", child.path.to_str().unwrap()]);
        assert!(checkout.check(&HashSet::new()).is_err());
        run(&root, &["worktree", "unlock", child.path.to_str().unwrap()]);
        run(&child.path, &["bisect", "start"]);
        assert!(checkout.release(&HashSet::new()).is_err());
        run(&child.path, &["bisect", "reset"]);
        run(&child.path, &["checkout", "-b", "tcode/other"]);
        assert!(checkout.release(&HashSet::new()).is_err());
        run(&child.path, &["checkout", "--detach"]);
        commit_file(&child.path, "change", "only here\n", "detached change");
        assert!(checkout.release(&HashSet::new()).is_err());
        run(&child.path, &["branch", "retained"]);
        checkout.release(&HashSet::new()).unwrap();
        assert!(!child.path.exists());
        assert!(has_branch(&root, "retained"));
        assert!(!has_branch(&root, &child.branch));
        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn merge_back_refuses_either_dirty_side_without_changing_files() {
        for dirty_destination in [false, true] {
            let (temp, root) = scratch_repo("tcode-merge-dirty");
            let created = provision_for_test(&root, "dirty", &temp);
            commit_file(&created.path, "feature.txt", "feature\n", "feature");
            let (dirty, expected) = if dirty_destination {
                (&root, MergeBackError::DirtyDestination)
            } else {
                (&created.path, MergeBackError::DirtyWorktree)
            };
            std::fs::write(dirty.join("tracked.txt"), "uncommitted\n").unwrap();
            assert_eq!(
                merge_back(&root, &created.path, &created.branch),
                Err(expected)
            );
            assert_eq!(
                std::fs::read_to_string(dirty.join("tracked.txt")).unwrap(),
                "uncommitted\n"
            );
            assert!(!root.join("feature.txt").exists());
            let _ = std::fs::remove_dir_all(temp);
        }
    }

    #[test]
    fn seeding_copies_the_ignored_files_the_patterns_select() {
        let (temp, root) = scratch_repo("tcode-worktree-seed-test");
        commit_file(
            &root,
            ".gitignore",
            ".env*\nconfig/\nbuild/\n",
            "ignore local files",
        );
        std::fs::write(root.join(".env.local"), "TOKEN=test-only\n").unwrap();
        std::fs::create_dir_all(root.join("config/nested")).unwrap();
        std::fs::write(root.join("config/nested/settings.json"), "{}\n").unwrap();
        std::fs::create_dir(root.join("build")).unwrap();
        std::fs::write(root.join("build/out.bin"), "build output\n").unwrap();
        std::fs::write(root.join("notes.txt"), "untracked, not ignored\n").unwrap();
        std::fs::write(
            root.join(".worktreeinclude"),
            "# local build inputs\n.env*\nconfig/**/*.json\nnotes.txt\ntracked.txt\n",
        )
        .unwrap();
        let created = provision_for_test(&root, "seed", &temp);
        assert_eq!(created.seed_summary.copied_files, 2);
        assert!(created.seed_summary.skipped.is_empty());
        assert_eq!(
            std::fs::read_to_string(created.path.join(".env.local")).unwrap(),
            "TOKEN=test-only\n"
        );
        assert_eq!(
            std::fs::read_to_string(created.path.join("config/nested/settings.json")).unwrap(),
            "{}\n"
        );
        assert!(!created.path.join("build").exists());
        assert!(!created.path.join("notes.txt").exists());
        assert_eq!(
            std::fs::read_to_string(created.path.join("tracked.txt")).unwrap(),
            "initial\n"
        );
        remove(&root, &created.path).unwrap();
        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn removal_deletes_the_branch_only_when_it_has_no_commits_of_its_own() {
        let (temp, root) = scratch_repo("tcode-worktree-branch-removal");
        let untouched = provision_for_test(&root, "untouched", &temp);
        let worked = provision_for_test(&root, "worked", &temp);
        commit_file(&worked.path, "feature.txt", "feature\n", "feature");
        let vanished = provision_for_test(&root, "vanished", &temp);
        let _ = std::fs::remove_dir_all(&vanished.path);

        for created in [&untouched, &worked, &vanished] {
            remove(&root, &created.path).unwrap();
        }
        assert!(!has_branch(&root, &untouched.branch));
        assert!(!has_branch(&root, &vanished.branch));
        assert!(has_branch(&root, &worked.branch));
        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn worktrees_of_one_repository_share_its_directory_and_only_its() {
        let (temp, root) = scratch_repo("tcode-worktree-bucket");
        let (other_temp, same_name) = scratch_repo("tcode-worktree-bucket-same-name");
        assert_eq!(root.file_name(), same_name.file_name());
        let first = provision_for_test(&root, "first", &temp);
        let bucket = first.path.parent().unwrap();

        let nested = provision(&first.path, "nested", None, &temp).unwrap();
        assert_eq!(nested.path.parent(), Some(bucket));
        assert_eq!(nested.base, first.branch);
        assert!(registered_worktree(&root, &nested.path).unwrap().is_some());
        std::fs::create_dir(first.path.join("sub")).unwrap();
        assert!(matches!(
            provision(&first.path.join("sub"), "inner", None, &temp),
            Err(ProvisionError::NotRepositoryRoot { .. })
        ));

        let escaped = provision(&root, "../escape", None, &temp).unwrap();
        assert_eq!(escaped.path.parent(), Some(bucket));

        let other = provision_for_test(&same_name, "first", &temp);
        assert_ne!(other.path.parent(), Some(bucket));
        assert!(
            registered_worktree(&same_name, &other.path)
                .unwrap()
                .is_some()
        );
        let _ = std::fs::remove_dir_all(temp);
        let _ = std::fs::remove_dir_all(other_temp);
    }
}

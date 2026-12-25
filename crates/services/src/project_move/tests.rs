use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use agent::ProviderKind;
use tcode_core::project::{OwnedWorktree, Project, SessionMeta, WorktreeInfo};

use super::*;

fn git_in(dir: &Path, args: &[&str]) -> String {
    let out = crate::process::command("git")
        .args(args)
        .current_dir(dir)
        .envs([
            ("GIT_OPTIONAL_LOCKS", "0"),
            ("GIT_AUTHOR_NAME", "tcode"),
            ("GIT_AUTHOR_EMAIL", "tcode@localhost"),
            ("GIT_COMMITTER_NAME", "tcode"),
            ("GIT_COMMITTER_EMAIL", "tcode@localhost"),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn status(dir: &Path) -> String {
    git_in(
        dir,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=all",
        ],
    )
}

fn untouched(dir: &Path) -> (String, Vec<u8>, Vec<u8>, String) {
    let git_path = |name: &str| {
        let p = PathBuf::from(git_in(dir, &["rev-parse", "--git-path", name]).trim());
        if p.is_absolute() { p } else { dir.join(p) }
    };
    (
        status(dir),
        std::fs::read(git_path("index")).unwrap(),
        std::fs::read(git_path("HEAD")).unwrap(),
        git_in(dir, &["stash", "list", "--format=%H %s"]),
    )
}

fn dirty(dir: &Path, tag: &str) {
    std::fs::write(dir.join("staged.txt"), format!("staged {tag}\n")).unwrap();
    git_in(dir, &["add", "staged.txt"]);
    std::fs::write(
        dir.join("staged.txt"),
        format!("staged then changed {tag}\n"),
    )
    .unwrap();
    std::fs::write(dir.join("tracked.txt"), format!("unstaged {tag}\n")).unwrap();
    std::fs::write(dir.join(format!("untracked-{tag}.txt")), "new\n").unwrap();
    std::fs::remove_file(dir.join("gone.txt")).unwrap();
    git_in(dir, &["rm", "--quiet", "--cached", "removed.txt"]);
}

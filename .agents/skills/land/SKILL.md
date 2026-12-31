---
name: land
description: "Invoke when the maintainer asks to merge a pull request and finish up: merge, clean, sync, settle (合并清理同步, 收尾), or to force a merge (强制合并)."
---

# Land

Landing is four acts in order: **merge** the pull requests, **clean** what
they leave behind, **sync** `main`, **settle** the thread. The maintainer's
ask names how far to go, and "land" or all four words means all of it. The ask
covers the merge and the deletions below, for the pull requests this thread
worked on and any others it names.

This skill is derived from what the maintainer has asked for when closing work
and binds no one: where it disagrees with the Principles of
[CONTRIBUTING.md](../../../CONTRIBUTING.md) or with what the maintainer asks,
those win.

## Steps

1. **Merge.** For each pull request, in the order given:
   `gh pr merge <n> --merge --match-head-commit <sha>`, once its `CI` check
   has passed on that commit (CONTRIBUTING.md, *Review*). A run still going is
   watched to its end; one that failed stops the landing there, with the
   failure reported. Asked to **force** the merge, add `--admin` and merge now,
   whatever the checks say; that covers the pull requests of that ask and no
   later one. A pull request that no longer merges cleanly after an earlier
   one landed gets `main` merged into its branch first. Done when every one
   reads `MERGED`.
2. **Clean.** For each merged branch, remove what this thread made for it: the
   processes it started from that checkout, the worktree (its build target
   first, as the [`mbx` skill](../mbx/SKILL.md) says under *Disk*), the local
   branch, the remote branch, and its scratch files and throwaway profiles
   outside the repository. Another thread's worktree or branch stays unless
   the ask names it. Done when `git worktree list` and `git branch -a` show
   none of them.
3. **Sync.** `git fetch --prune`, then bring the main checkout's `main` to
   `origin/main` with `git pull --ff-only`. A main checkout with uncommitted
   changes or on another branch is someone's work in progress: fetch only and
   say so. The CI run that the merge starts on `main` is left to itself; the
   same content passed on the pull request. Done when `main` is `origin/main`,
   or the report says why it is not.
4. **Settle.** Report once: each pull request with its link and merge commit,
   what was removed, and anything left with its reason. Stop watching the pull
   requests, then settle the thread as the last call.

## GUI migration

Desktop, mobile and web now start Fuju. The Rust host owns sessions, agents, storage, authorization, Git and terminals. The GPUI reference remains available with `gpui-comparison`.

## Before and after

The gallery contains **216 matched state and theme pairs**. Original at left, Fuju at right. Both use the same saved session, worktree and viewport. Measurements include every RGB difference.

[Open the full-size gallery](https://github.com/jiayuqi7813/tcode/blob/7edc1962c688/docs/fuju-comparison/gallery.md) · [Source and reproduction](https://github.com/jiayuqi7813/tcode/blob/7edc1962c688/docs/fuju-comparison/README.md) · [Pixel differences](https://github.com/jiayuqi7813/tcode/blob/7edc1962c688/docs/fuju-comparison/metrics.json) · [Image and fixture hashes](https://github.com/jiayuqi7813/tcode/blob/7edc1962c688/docs/fuju-comparison/provenance.json)

## Verification

- All 31 managed desktop tests passed against the Rust host. Pane split actions were also checked on both sides of the 745px and 911px thresholds. The compact client also handled a long press, keyboard dismissal, moving threads into and out of Pinned, and navigation between saved machine groups.
- The production WebAssembly client passed asset verification (153 files and four integrity mappings). Real Chromium mouse and touch sessions opened and closed Bash in both themes and received both acknowledgments from Rust. Twelve open Git menus survived 72 viewport changes. Fresh project and scratch drafts both persisted text.
- The default Linux desktop build shipped the app, Rust host and native preview companion together. All three were checked. Sway displayed WebKit in the original and Fuju windows. A real HTML form received pointer and keyboard edits, including accented and Chinese text, and exchanged clipboard content with Fuju in both directions. X11 also loaded the local page. Native Wayland embedding requires libwayland-client 1.23 or later.
- Rust formatting and all-target workspace Clippy passed. Nextest ran 1,387 tests across 47 binaries and reported 1,383 passes, two failures and two timeouts. Seven additional tests were skipped. All four passed when rerun using the same binaries in fresh GUI sessions or a temporary directory with adequate disk space. A new test confirmed that the Fuju turn controls match the capabilities of every provider. The final full run included this test and passed all 1,388 runnable tests across 48 binaries on their first attempt, with seven skipped. The multi-block attachment test now uses its own PNG. Browser password and screenshot-comparator tests also passed.
- The compact reference runs the upstream phone example on Linux. Chromium uses a 390 × 844 viewport. Android ARM64 and macOS ARM64 managed builds completed. Native Windows, macOS, Android and iOS screenshot comparisons remain open. Existing Zed SSH entries refresh when the user opens that machine in Zed from Fuju.

Only the two browser sign-in pairs match pixel for pixel. The other 214 pairs differ, with up to 50.23% of pixels changed. For example, at 390 pixels wide the first line of the Threads setting for long commands fits one more word in Fuju. The General device-name field is two pixels wider in Fuju and sits one pixel higher.

<details><summary>Linux desktop · Light · Workspace</summary>

| State | GPUI | Fuju |
|---|---|---|
| Populated conversation |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/chat.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/chat.png)|
| Conversation with linked work |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/chat-linked.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/chat-linked.png)|
| Eight activity cards (1500 × 1000) |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/workspace-activity.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/workspace-activity.png)|
| Existing empty thread |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/empty.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/empty.png)|
| Welcome |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/empty-no-project.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/empty-no-project.png)|
| New thread |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/draft.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/draft.png)|
| Question |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/question.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/question.png)|
| Expanded work log |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/worklog-expanded.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/worklog-expanded.png)|
| Queued messages |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/queue.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/queue.png)|
| Work log |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/worklog.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/worklog.png)|
| Approval |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/approval.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/approval.png)|
| Markdown |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/markdown.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/markdown.png)|
| Command palette |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/palette.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/palette.png)|
| Grouped sidebar |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/sidebar-grouped.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/sidebar-grouped.png)|
| Flat sidebar |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/sidebar-flat.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/sidebar-flat.png)|
| Collapsed sidebar |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/sidebar-collapsed.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/sidebar-collapsed.png)|
| Settled threads folded |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/sidebar-settled-folded.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/sidebar-settled-folded.png)|
| Project folded |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/sidebar-project-folded.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/sidebar-project-folded.png)|
| Split right |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/panes-columns.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/panes-columns.png)|
| Split down |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/panes-rows.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/panes-rows.png)|
| Model menu |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/composer-models.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/composer-models.png)|
| Permission menu |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/composer-permissions.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/composer-permissions.png)|
| Project menu |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/project-menu.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/project-menu.png)|

</details>

<details><summary>Linux desktop · Light · Machines</summary>

| State | GPUI | Fuju |
|---|---|---|
| Machines |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/machines.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/machines.png)|
| Pairing form |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/pair.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/pair.png)|
| Saved two-machine group |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/machines-saved-group.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/machines-saved-group.png)|
| Group workspace |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/sidebar-machine-group.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/sidebar-machine-group.png)|

</details>

<details><summary>Linux desktop · Light · Tools</summary>

| State | GPUI | Fuju |
|---|---|---|
| Changes |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/diff.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/diff.png)|
| Expanded changes |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/diff-expanded.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/diff-expanded.png)|
| Commit dialog |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/git-commit.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/git-commit.png)|
| Plan |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/plan.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/plan.png)|
| Plan with linked work |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/plan-linked.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/plan-linked.png)|
| Changes with linked work |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/diff-linked.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/diff-linked.png)|
| Terminal |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/terminal.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/terminal.png)|
| Subagents |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/agents.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/agents.png)|
| Pull requests |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/pull-requests.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/pull-requests.png)|
| Linked pull requests |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/pull-requests-linked.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/pull-requests-linked.png)|
| Pull request detail |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/pull-request-detail.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/pull-request-detail.png)|
| Preview |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/preview.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/preview.png)|

</details>

<details><summary>Linux desktop · Light · Settings</summary>

| State | GPUI | Fuju |
|---|---|---|
| General |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-general.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-general.png)|
| Remote |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-remote.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-remote.png)|
| Shared spaces |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-spaces.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-spaces.png)|
| Machine group |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-group.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-group.png)|
| Traverse |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-traverse.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-traverse.png)|
| Threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-threads.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-threads.png)|
| Project thread rules |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-project-thread-rules.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-project-thread-rules.png)|
| Control |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-control.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-control.png)|
| Collaboration |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-collaboration.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-collaboration.png)|
| Harnesses |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-harnesses.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-harnesses.png)|
| Harness installation |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-harness-install.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-harness-install.png)|
| Harness account |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-harness-account.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-harness-account.png)|
| ACP marketplace |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-acp-marketplace.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-acp-marketplace.png)|
| Git platforms |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-git-platforms.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-git-platforms.png)|
| Connect a Git host |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-git-host.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-git-host.png)|
| Paused Forgejo host |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-host-managed.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-host-managed.png)|
| Add Git platform |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-add-git-platform.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-add-git-platform.png)|
| Usage |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-usage.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-usage.png)|
| Plugins |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-plugins.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-plugins.png)|
| Archived threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-archived.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-archived.png)|
| New collaboration |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-new-collaboration.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-new-collaboration.png)|
| Edit a collaboration |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-edit-collaboration.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-edit-collaboration.png)|
| Collaboration model guide |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-model-guide.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-model-guide.png)|
| Plugin catalog |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-browse-plugins.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-browse-plugins.png)|
| Custom ACP harness |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-acp-custom.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-acp-custom.png)|
| Computer use |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-computer-use.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-computer-use.png)|
| Preview |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-preview.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-preview.png)|
| Maintenance |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-maintenance.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-maintenance.png)|

</details>

<details><summary>Linux desktop · Light · Dialogs</summary>

| State | GPUI | Fuju |
|---|---|---|
| Legacy migration in progress |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/migration-progress.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/migration-progress.png)|
| Legacy migration failure |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/migration-failure.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/migration-failure.png)|
| Archive confirmation |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/archive-confirmation.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/archive-confirmation.png)|
| Restore defaults confirmation |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/gpui/settings-restore-confirmation.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/light/fuju/settings-restore-confirmation.png)|

</details>

<details><summary>Linux desktop · Dark · Workspace</summary>

| State | GPUI | Fuju |
|---|---|---|
| Populated conversation |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/chat.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/chat.png)|
| Conversation with linked work |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/chat-linked.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/chat-linked.png)|
| Eight activity cards (1500 × 1000) |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/workspace-activity.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/workspace-activity.png)|
| Existing empty thread |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/empty.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/empty.png)|
| Welcome |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/empty-no-project.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/empty-no-project.png)|
| New thread |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/draft.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/draft.png)|
| Question |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/question.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/question.png)|
| Expanded work log |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/worklog-expanded.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/worklog-expanded.png)|
| Queued messages |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/queue.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/queue.png)|
| Work log |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/worklog.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/worklog.png)|
| Approval |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/approval.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/approval.png)|
| Markdown |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/markdown.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/markdown.png)|
| Command palette |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/palette.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/palette.png)|
| Grouped sidebar |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/sidebar-grouped.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/sidebar-grouped.png)|
| Flat sidebar |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/sidebar-flat.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/sidebar-flat.png)|
| Collapsed sidebar |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/sidebar-collapsed.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/sidebar-collapsed.png)|
| Settled threads folded |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/sidebar-settled-folded.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/sidebar-settled-folded.png)|
| Project folded |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/sidebar-project-folded.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/sidebar-project-folded.png)|
| Split right |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/panes-columns.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/panes-columns.png)|
| Split down |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/panes-rows.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/panes-rows.png)|
| Model menu |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/composer-models.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/composer-models.png)|
| Permission menu |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/composer-permissions.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/composer-permissions.png)|
| Project menu |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/project-menu.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/project-menu.png)|

</details>

<details><summary>Linux desktop · Dark · Machines</summary>

| State | GPUI | Fuju |
|---|---|---|
| Machines |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/machines.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/machines.png)|
| Pairing form |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/pair.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/pair.png)|
| Saved two-machine group |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/machines-saved-group.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/machines-saved-group.png)|
| Group workspace |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/sidebar-machine-group.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/sidebar-machine-group.png)|

</details>

<details><summary>Linux desktop · Dark · Tools</summary>

| State | GPUI | Fuju |
|---|---|---|
| Changes |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/diff.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/diff.png)|
| Expanded changes |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/diff-expanded.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/diff-expanded.png)|
| Commit dialog |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/git-commit.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/git-commit.png)|
| Plan |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/plan.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/plan.png)|
| Plan with linked work |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/plan-linked.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/plan-linked.png)|
| Changes with linked work |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/diff-linked.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/diff-linked.png)|
| Terminal |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/terminal.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/terminal.png)|
| Subagents |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/agents.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/agents.png)|
| Pull requests |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/pull-requests.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/pull-requests.png)|
| Linked pull requests |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/pull-requests-linked.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/pull-requests-linked.png)|
| Pull request detail |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/pull-request-detail.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/pull-request-detail.png)|
| Preview |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/preview.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/preview.png)|

</details>

<details><summary>Linux desktop · Dark · Settings</summary>

| State | GPUI | Fuju |
|---|---|---|
| General |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-general.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-general.png)|
| Remote |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-remote.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-remote.png)|
| Shared spaces |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-spaces.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-spaces.png)|
| Machine group |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-group.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-group.png)|
| Traverse |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-traverse.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-traverse.png)|
| Threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-threads.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-threads.png)|
| Project thread rules |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-project-thread-rules.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-project-thread-rules.png)|
| Control |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-control.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-control.png)|
| Collaboration |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-collaboration.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-collaboration.png)|
| Harnesses |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-harnesses.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-harnesses.png)|
| Harness installation |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-harness-install.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-harness-install.png)|
| Harness account |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-harness-account.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-harness-account.png)|
| ACP marketplace |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-acp-marketplace.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-acp-marketplace.png)|
| Git platforms |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-git-platforms.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-git-platforms.png)|
| Connect a Git host |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-git-host.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-git-host.png)|
| Paused Forgejo host |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-host-managed.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-host-managed.png)|
| Add Git platform |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-add-git-platform.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-add-git-platform.png)|
| Usage |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-usage.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-usage.png)|
| Plugins |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-plugins.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-plugins.png)|
| Archived threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-archived.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-archived.png)|
| New collaboration |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-new-collaboration.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-new-collaboration.png)|
| Edit a collaboration |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-edit-collaboration.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-edit-collaboration.png)|
| Collaboration model guide |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-model-guide.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-model-guide.png)|
| Plugin catalog |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-browse-plugins.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-browse-plugins.png)|
| Custom ACP harness |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-acp-custom.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-acp-custom.png)|
| Computer use |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-computer-use.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-computer-use.png)|
| Preview |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-preview.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-preview.png)|
| Maintenance |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-maintenance.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-maintenance.png)|

</details>

<details><summary>Linux desktop · Dark · Dialogs</summary>

| State | GPUI | Fuju |
|---|---|---|
| Legacy migration in progress |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/migration-progress.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/migration-progress.png)|
| Legacy migration failure |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/migration-failure.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/migration-failure.png)|
| Archive confirmation |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/archive-confirmation.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/archive-confirmation.png)|
| Restore defaults confirmation |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/gpui/settings-restore-confirmation.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-x11/dark/fuju/settings-restore-confirmation.png)|

</details>

<details><summary>Linux compact window · Light · Mobile navigation</summary>

| State | GPUI | Fuju |
|---|---|---|
| Machines |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/machines.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/machines.png)|
| Pair |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/pair.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/pair.png)|
| Saved machine group |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/compact-machines-saved-group.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/compact-machines-saved-group.png)|
| Machine group workspace |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/compact-sidebar-machine-group.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/compact-sidebar-machine-group.png)|
| Grouped threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/threads.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/threads.png)|
| Flat threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/threads-flat.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/threads-flat.png)|
| Thread |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/chat.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/chat.png)|
| Panel |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/panel.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/panel.png)|
| Pull request detail |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/pull-request-detail.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/pull-request-detail.png)|
| Settings |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings.png)|
| Thread context menu |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/arrange-menu.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/arrange-menu.png)|
| Arrange threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/arrange.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/arrange.png)|

</details>

<details><summary>Linux compact window · Light · Settings</summary>

| State | GPUI | Fuju |
|---|---|---|
| General |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-general.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-general.png)|
| Threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-threads.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-threads.png)|
| Control |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-control.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-control.png)|
| Collaboration |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-collaboration.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-collaboration.png)|
| Harnesses |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-harnesses.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-harnesses.png)|
| Git platforms |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-git-platforms.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-git-platforms.png)|
| Usage |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-usage.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-usage.png)|
| Plugins |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-plugins.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-plugins.png)|
| Archived threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-archived.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-archived.png)|
| Computer use |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-computer-use.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-computer-use.png)|
| Maintenance |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-maintenance.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-maintenance.png)|
| Project thread rules |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-thread-rules.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-thread-rules.png)|
| Git platform |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-source-control-host.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-source-control-host.png)|
| Harness account |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-harness-detail.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-harness-detail.png)|
| Claude Code plugin settings |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/gpui/settings-plugins-harness.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/light/fuju/settings-plugins-harness.png)|

</details>

<details><summary>Linux compact window · Dark · Mobile navigation</summary>

| State | GPUI | Fuju |
|---|---|---|
| Machines |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/machines.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/machines.png)|
| Pair |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/pair.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/pair.png)|
| Saved machine group |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/compact-machines-saved-group.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/compact-machines-saved-group.png)|
| Machine group workspace |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/compact-sidebar-machine-group.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/compact-sidebar-machine-group.png)|
| Grouped threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/threads.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/threads.png)|
| Flat threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/threads-flat.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/threads-flat.png)|
| Thread |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/chat.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/chat.png)|
| Panel |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/panel.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/panel.png)|
| Pull request detail |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/pull-request-detail.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/pull-request-detail.png)|
| Settings |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings.png)|
| Thread context menu |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/arrange-menu.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/arrange-menu.png)|
| Arrange threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/arrange.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/arrange.png)|

</details>

<details><summary>Linux compact window · Dark · Settings</summary>

| State | GPUI | Fuju |
|---|---|---|
| General |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-general.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-general.png)|
| Threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-threads.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-threads.png)|
| Control |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-control.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-control.png)|
| Collaboration |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-collaboration.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-collaboration.png)|
| Harnesses |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-harnesses.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-harnesses.png)|
| Git platforms |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-git-platforms.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-git-platforms.png)|
| Usage |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-usage.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-usage.png)|
| Plugins |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-plugins.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-plugins.png)|
| Archived threads |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-archived.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-archived.png)|
| Computer use |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-computer-use.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-computer-use.png)|
| Maintenance |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-maintenance.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-maintenance.png)|
| Project thread rules |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-thread-rules.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-thread-rules.png)|
| Git platform |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-source-control-host.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-source-control-host.png)|
| Harness account |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-harness-detail.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-harness-detail.png)|
| Claude Code plugin settings |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/gpui/settings-plugins-harness.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-compact/dark/fuju/settings-plugins-harness.png)|

</details>

<details><summary>Mobile web · Light · Browser routes</summary>

| State | GPUI | Fuju |
|---|---|---|
| Sign in to the host |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/gpui/browser-sign-in.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/fuju/browser-sign-in.png)|
| Workspace |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/gpui/web-narrow-workspace.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/fuju/web-narrow-workspace.png)|
| Thread |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/gpui/web-narrow-thread.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/fuju/web-narrow-thread.png)|
| Settings |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/gpui/web-narrow-settings.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/fuju/web-narrow-settings.png)|
| Command palette |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/gpui/web-narrow-palette.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/fuju/web-narrow-palette.png)|
| Changes |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/gpui/web-narrow-diff.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/fuju/web-narrow-diff.png)|
| Plan |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/gpui/web-narrow-plan.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/fuju/web-narrow-plan.png)|
| Pull requests |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/gpui/web-narrow-pull-requests.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/fuju/web-narrow-pull-requests.png)|
| Terminal |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/gpui/web-narrow-terminal.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/light/fuju/web-narrow-terminal.png)|

</details>

<details><summary>Mobile web · Dark · Browser routes</summary>

| State | GPUI | Fuju |
|---|---|---|
| Sign in to the host |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/gpui/browser-sign-in.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/fuju/browser-sign-in.png)|
| Workspace |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/gpui/web-narrow-workspace.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/fuju/web-narrow-workspace.png)|
| Thread |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/gpui/web-narrow-thread.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/fuju/web-narrow-thread.png)|
| Settings |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/gpui/web-narrow-settings.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/fuju/web-narrow-settings.png)|
| Command palette |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/gpui/web-narrow-palette.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/fuju/web-narrow-palette.png)|
| Changes |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/gpui/web-narrow-diff.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/fuju/web-narrow-diff.png)|
| Plan |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/gpui/web-narrow-plan.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/fuju/web-narrow-plan.png)|
| Pull requests |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/gpui/web-narrow-pull-requests.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/fuju/web-narrow-pull-requests.png)|
| Terminal |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/gpui/web-narrow-terminal.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/mobile-web/dark/fuju/web-narrow-terminal.png)|

</details>

<details><summary>Linux Wayland desktop · Light · Tools</summary>

| State | GPUI | Fuju |
|---|---|---|
| Preview |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-wayland/light/gpui/preview.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-wayland/light/fuju/preview.png)|

</details>

<details><summary>Linux Wayland desktop · Dark · Tools</summary>

| State | GPUI | Fuju |
|---|---|---|
| Preview |![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-wayland/dark/gpui/preview.png)|![](https://raw.githubusercontent.com/jiayuqi7813/tcode/7edc196/docs/fuju-comparison/linux-wayland/dark/fuju/preview.png)|

</details>

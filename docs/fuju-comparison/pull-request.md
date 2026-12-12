## GUI migration

Desktop, mobile and Web use Fuju. The Rust host continues to provide sessions, storage, Git and terminals.

## Screenshot comparison

403 matched state and theme pairs. GPUI is on the left and Fuju on the right. Where both themes have been captured, light appears above dark. Each image contains the original full-resolution pixels.

6 pairs have identical RGB pixels. The largest changed-pixel fraction is 80.05%.

[Full-size PNGs and measurements](https://github.com/jiayuqi7813/tcode/blob/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/gallery.md) · [Capture records](https://github.com/jiayuqi7813/tcode/blob/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/provenance.json) · [Interaction inventory](https://github.com/jiayuqi7813/tcode/blob/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/interaction-coverage.md)

## Verification

- The original and Fuju Linux X11 applications and the 390 × 844 Linux phone example were exercised with identical synthetic profiles. Both desktop terminal themes ran a live shell. Embedded Preview requested and rendered a local HTTP document.
- Whole-window mean absolute RGB channel differences, on a 0–255 scale, are 0.55 and 0.60 for desktop chat in light and dark mode, 0.69 and 0.32 for the desktop command palette, and 1.31 and 1.30 for the compact thread. The native rename editor accepts the full title and retains focus across host updates.
- Both desktop image viewers draw all 259,200 attachment pixels at their original coordinates. In compact windows the displayed attachment bounds agree in both themes. All 64,082 pixels inside the scaled compact attachment match in light and dark mode. The gallery includes the thread title menu and tools inspector, ACP argument validation, mobile machine actions, Harness account screens, browser authentication and settings.
- The checkout branch menu now opens at the footer control. Its measured whole-window error dropped from 68.34 to 1.96 in the light theme and from 10.13 to 2.24 in the dark theme.
- Fourteen captures exercise project selection, creation, path validation and the move-files option across both themes. The model guide now displays the stored text, its Written status and the research action. The light and dark desktop model guide errors are 2.19 and 1.70.
- All 61 managed desktop regression tests passed against the real Linux host at commit f499227, including the searchable draft project picker and keyboard-accessible thread menu. The revised light approval view reduced mean channel error from 4.46 to 1.99.
- Twelve desktop Web comparisons from earlier builds record the PR files, review summary, approval verdict, discussion, reviewer search and label search. The two running applications consumed the same synthetic pull request through the host protocol.
- In the 390 × 844 phone layout the linked PR list opens one pixel lower in Fuju. Its whole-window RGB error is 1.86 in light mode and 1.62 in dark mode.
- The searchable draft project chooser has six new comparisons across two themes, covering the initial list, filtered results and no matches.
- Each full-size pair records the client and fixture hashes. Further conditional views, and native Windows, macOS, Android and iOS comparisons, are still outstanding.
- All four visual tooling tests passed. Compact usage error fell from 6.13 to 0.99 in light mode and from 5.03 to 1.01 in dark mode. Desktop markdown measured 0.66 and 0.84. The decision model picker now shows the same number of rows. Its light and dark errors fell from 4.79 and 4.02 to 4.51 and 3.68. Focus outline, tab padding and popup position still differ.
- Web release verification remains incomplete. The optimizer received SIGKILL during the eee848a publish attempt.

<details><summary>Linux desktop (116 views)</summary>

**Subagents** · light then dark

![Subagents](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/agents.webp)

**Approval** · light then dark

![Approval](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/approval.webp)

**Archive confirmation** · light then dark

![Archive confirmation](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/archive-confirmation.webp)

**Populated conversation** · light then dark

![Populated conversation](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/chat.webp)

**Conversation with linked work** · light then dark

![Conversation with linked work](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/chat-linked.webp)

**Composer branches** · light then dark

![Composer branches](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/composer-branches.webp)

**Composer context edit** · dark

![Composer context edit](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/composer-context-edit.webp)

**Composer context observed** · light then dark

![Composer context observed](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/composer-context-observed.webp)

**Composer context window** · light then dark

![Composer context window](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/composer-context-window.webp)

**Composer file mentions** · light then dark

![Composer file mentions](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/composer-file-mentions.webp)

**Model menu** · light then dark

![Model menu](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/composer-models.webp)

**Permission menu** · light then dark

![Permission menu](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/composer-permissions.webp)

**Composer slash commands** · light

![Composer slash commands](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/composer-slash-commands.webp)

**Composer workspace picker** · light then dark

![Composer workspace picker](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/composer-workspace-picker.webp)

**Composer worktree base** · light then dark

![Composer worktree base](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/composer-worktree-base.webp)

**Changes** · light then dark

![Changes](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/diff.webp)

**Expanded changes** · light then dark

![Expanded changes](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/diff-expanded.webp)

**Changes with linked work** · light then dark

![Changes with linked work](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/diff-linked.webp)

**New thread** · light then dark

![New thread](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/draft.webp)

**Draft project filter** · light then dark

![Draft project filter](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/draft-project-filter.webp)

**Draft project no matches** · light then dark

![Draft project no matches](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/draft-project-no-matches.webp)

**Draft project picker** · light then dark

![Draft project picker](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/draft-project-picker.webp)

**Existing empty thread** · light then dark

![Existing empty thread](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/empty.webp)

**Welcome** · light then dark

![Welcome](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/empty-no-project.webp)

**Commit dialog** · light then dark

![Commit dialog](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/git-commit.webp)

**Header agent tools** · light then dark

![Header agent tools](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/header-agent-tools.webp)

**Header git menu** · light then dark

![Header git menu](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/header-git-menu.webp)

**Header open menu** · light then dark

![Header open menu](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/header-open-menu.webp)

**Header title menu** · light then dark

![Header title menu](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/header-title-menu.webp)

**Image viewer** · light then dark

![Image viewer](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/image-viewer.webp)

**Machines** · light then dark

![Machines](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/machines.webp)

**Saved two-machine group** · light then dark

![Saved two-machine group](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/machines-saved-group.webp)

**Markdown** · light then dark

![Markdown](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/markdown.webp)

**Legacy migration failure** · light then dark

![Legacy migration failure](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/migration-failure.webp)

**Legacy migration in progress** · light then dark

![Legacy migration in progress](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/migration-progress.webp)

**Pairing form** · light then dark

![Pairing form](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/pair.webp)

**Command palette** · light then dark

![Command palette](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/palette.webp)

**Pane menu** · light then dark

![Pane menu](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/pane-menu.webp)

**Split right** · light then dark

![Split right](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/panes-columns.webp)

**Split down** · light then dark

![Split down](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/panes-rows.webp)

**Plan** · light then dark

![Plan](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/plan.webp)

**Plan with linked work** · light then dark

![Plan with linked work](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/plan-linked.webp)

**Pr link dialog** · light

![Pr link dialog](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/pr-link-dialog.webp)

**Pr link empty** · light then dark

![Pr link empty](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/pr-link-empty.webp)

**Pr link invalid** · light then dark

![Pr link invalid](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/pr-link-invalid.webp)

**Preview** · light then dark

![Preview](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/preview.webp)

**Project add** · light then dark

![Project add](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/project-add.webp)

**Project add create** · light then dark

![Project add create](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/project-add-create.webp)

**Project add filter** · light then dark

![Project add filter](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/project-add-filter.webp)

**Project add folder** · light then dark

![Project add folder](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/project-add-folder.webp)

**Project archive all** · light then dark

![Project archive all](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/project-archive-all.webp)

**Project change path** · light then dark

![Project change path](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/project-change-path.webp)

**Project change path invalid** · light then dark

![Project change path invalid](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/project-change-path-invalid.webp)

**Project change path move** · light then dark

![Project change path move](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/project-change-path-move.webp)

**Project icon** · light then dark

![Project icon](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/project-icon.webp)

**Project menu** · light then dark

![Project menu](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/project-menu.webp)

**Project remove** · light then dark

![Project remove](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/project-remove.webp)

**Pull request detail** · light then dark

![Pull request detail](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/pull-request-detail.webp)

**Pull requests** · light then dark

![Pull requests](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/pull-requests.webp)

**Linked pull requests** · light then dark

![Linked pull requests](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/pull-requests-linked.webp)

**Question** · light then dark

![Question](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/question.webp)

**Queued messages** · light then dark

![Queued messages](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/queue.webp)

**Custom ACP harness** · light then dark

![Custom ACP harness](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-acp-custom.webp)

**Settings acp custom arguments** · light then dark

![Settings acp custom arguments](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-acp-custom-arguments.webp)

**ACP marketplace** · light then dark

![ACP marketplace](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-acp-marketplace.webp)

**Add Git platform** · light then dark

![Add Git platform](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-add-git-platform.webp)

**Archived threads** · light then dark

![Archived threads](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-archived.webp)

**Plugin catalog** · light then dark

![Plugin catalog](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-browse-plugins.webp)

**Collaboration** · light then dark

![Collaboration](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-collaboration.webp)

**Computer use** · light then dark

![Computer use](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-computer-use.webp)

**Control** · light then dark

![Control](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-control.webp)

**Settings decision models** · light then dark

![Settings decision models](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-decision-models.webp)

**Edit a collaboration** · light then dark

![Edit a collaboration](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-edit-collaboration.webp)

**General** · light then dark

![General](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-general.webp)

**Connect a Git host** · light then dark

![Connect a Git host](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-git-host.webp)

**Git platforms** · light then dark

![Git platforms](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-git-platforms.webp)

**Machine group** · light then dark

![Machine group](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-group.webp)

**Harness account** · light then dark

![Harness account](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-harness-account.webp)

**Settings harness acp installed** · light

![Settings harness acp installed](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-harness-acp-installed.webp)

**Settings harness acp remove** · light

![Settings harness acp remove](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-harness-acp-remove.webp)

**Settings harness add account** · light then dark

![Settings harness add account](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-harness-add-account.webp)

**Harness installation** · light then dark

![Harness installation](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-harness-install.webp)

**Settings harness permissions** · light then dark

![Settings harness permissions](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-harness-permissions.webp)

**Settings harness profile** · light then dark

![Settings harness profile](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-harness-profile.webp)

**Harnesses** · light then dark

![Harnesses](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-harnesses.webp)

**Paused Forgejo host** · light then dark

![Paused Forgejo host](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-host-managed.webp)

**Maintenance** · light then dark

![Maintenance](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-maintenance.webp)

**Collaboration model guide** · light then dark

![Collaboration model guide](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-model-guide.webp)

**Settings model guide empty** · light then dark

![Settings model guide empty](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-model-guide-empty.webp)

**New collaboration** · light then dark

![New collaboration](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-new-collaboration.webp)

**Plugins** · light then dark

![Plugins](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-plugins.webp)

**Preview** · light then dark

![Preview](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-preview.webp)

**Project thread rules** · light then dark

![Project thread rules](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-project-thread-rules.webp)

**Remote** · light then dark

![Remote](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-remote.webp)

**Restore defaults confirmation** · light then dark

![Restore defaults confirmation](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-restore-confirmation.webp)

**Shared spaces** · light then dark

![Shared spaces](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-spaces.webp)

**Threads** · light then dark

![Threads](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-threads.webp)

**Traverse** · light then dark

![Traverse](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-traverse.webp)

**Usage** · light then dark

![Usage](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/settings-usage.webp)

**Collapsed sidebar** · light then dark

![Collapsed sidebar](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/sidebar-collapsed.webp)

**Flat sidebar** · light then dark

![Flat sidebar](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/sidebar-flat.webp)

**Grouped sidebar** · light then dark

![Grouped sidebar](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/sidebar-grouped.webp)

**Group workspace** · light then dark

![Group workspace](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/sidebar-machine-group.webp)

**Project folded** · light then dark

![Project folded](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/sidebar-project-folded.webp)

**Settled threads folded** · light then dark

![Settled threads folded](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/sidebar-settled-folded.webp)

**Terminal** · light then dark

![Terminal](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/terminal.webp)

**Thread delete** · light then dark

![Thread delete](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/thread-delete.webp)

**Thread export** · light then dark

![Thread export](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/thread-export.webp)

**Thread menu** · light then dark

![Thread menu](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/thread-menu.webp)

**Thread move** · light then dark

![Thread move](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/thread-move.webp)

**Thread move selected** · light then dark

![Thread move selected](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/thread-move-selected.webp)

**Thread move targets** · light then dark

![Thread move targets](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/thread-move-targets.webp)

**Thread rename** · light then dark

![Thread rename](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/thread-rename.webp)

**Work log** · light then dark

![Work log](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/worklog.webp)

**Expanded work log** · light then dark

![Expanded work log](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/worklog-expanded.webp)

**Eight activity cards (1500 × 1000)** · light then dark

![Eight activity cards (1500 × 1000)](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-x11/workspace-activity.webp)

</details>

<details><summary>Linux compact window (44 views)</summary>

**Arrange threads** · light then dark

![Arrange threads](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/arrange.webp)

**Thread context menu** · light then dark

![Thread context menu](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/arrange-menu.webp)

**Thread** · light then dark

![Thread](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/chat.webp)

**Compact activity agents** · light then dark

![Compact activity agents](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/compact-activity-agents.webp)

**Compact activity pull requests** · light then dark

![Compact activity pull requests](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/compact-activity-pull-requests.webp)

**Compact activity shortcuts** · light then dark

![Compact activity shortcuts](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/compact-activity-shortcuts.webp)

**Compact machine actions** · light then dark

![Compact machine actions](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/compact-machine-actions.webp)

**Compact machine remove** · light then dark

![Compact machine remove](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/compact-machine-remove.webp)

**Saved machine group** · light then dark

![Saved machine group](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/compact-machines-saved-group.webp)

**Compact pair invalid** · light then dark

![Compact pair invalid](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/compact-pair-invalid.webp)

**Machine group workspace** · light then dark

![Machine group workspace](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/compact-sidebar-machine-group.webp)

**Composer branches** · light then dark

![Composer branches](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/composer-branches.webp)

**Composer context edit** · dark

![Composer context edit](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/composer-context-edit.webp)

**Composer context invalid** · dark

![Composer context invalid](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/composer-context-invalid.webp)

**Composer context observed** · light then dark

![Composer context observed](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/composer-context-observed.webp)

**Composer context window** · light then dark

![Composer context window](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/composer-context-window.webp)

**Image viewer** · light then dark

![Image viewer](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/image-viewer.webp)

**Machines** · light then dark

![Machines](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/machines.webp)

**Pair** · light then dark

![Pair](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/pair.webp)

**Panel** · light then dark

![Panel](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/panel.webp)

**Pull request detail** · light then dark

![Pull request detail](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/pull-request-detail.webp)

**Settings** · light then dark

![Settings](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings.webp)

**Archived threads** · light then dark

![Archived threads](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-archived.webp)

**Collaboration** · light then dark

![Collaboration](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-collaboration.webp)

**Computer use** · light then dark

![Computer use](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-computer-use.webp)

**Control** · light then dark

![Control](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-control.webp)

**General** · light then dark

![General](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-general.webp)

**Git platforms** · light then dark

![Git platforms](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-git-platforms.webp)

**Settings harness acp installed** · light

![Settings harness acp installed](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-harness-acp-installed.webp)

**Settings harness acp remove** · light

![Settings harness acp remove](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-harness-acp-remove.webp)

**Settings harness add account** · light then dark

![Settings harness add account](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-harness-add-account.webp)

**Harness account** · light then dark

![Harness account](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-harness-detail.webp)

**Settings harness permissions** · light then dark

![Settings harness permissions](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-harness-permissions.webp)

**Settings harness profile** · light then dark

![Settings harness profile](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-harness-profile.webp)

**Harnesses** · light then dark

![Harnesses](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-harnesses.webp)

**Maintenance** · light then dark

![Maintenance](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-maintenance.webp)

**Plugins** · light then dark

![Plugins](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-plugins.webp)

**Claude Code plugin settings** · light then dark

![Claude Code plugin settings](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-plugins-harness.webp)

**Git platform** · light then dark

![Git platform](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-source-control-host.webp)

**Project thread rules** · light then dark

![Project thread rules](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-thread-rules.webp)

**Threads** · light then dark

![Threads](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-threads.webp)

**Usage** · light then dark

![Usage](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/settings-usage.webp)

**Grouped threads** · light then dark

![Grouped threads](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/threads.webp)

**Flat threads** · light then dark

![Flat threads](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-compact/threads-flat.webp)

</details>

<details><summary>Mobile web (23 views)</summary>

**Browser login** · light then dark

![Browser login](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/browser-login.webp)

**Sign in to the host** · light then dark

![Sign in to the host](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/browser-sign-in.webp)

**Settings archived** · light then dark

![Settings archived](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/settings-archived.webp)

**Settings collaboration** · light then dark

![Settings collaboration](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/settings-collaboration.webp)

**Settings computer use** · light then dark

![Settings computer use](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/settings-computer-use.webp)

**Settings control** · light then dark

![Settings control](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/settings-control.webp)

**Settings git platforms** · light then dark

![Settings git platforms](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/settings-git-platforms.webp)

**Settings harness install** · light then dark

![Settings harness install](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/settings-harness-install.webp)

**Settings harnesses** · light then dark

![Settings harnesses](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/settings-harnesses.webp)

**Settings maintenance** · light then dark

![Settings maintenance](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/settings-maintenance.webp)

**Settings plugins** · light then dark

![Settings plugins](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/settings-plugins.webp)

**Settings remote** · light then dark

![Settings remote](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/settings-remote.webp)

**Settings threads** · light then dark

![Settings threads](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/settings-threads.webp)

**Settings usage** · light then dark

![Settings usage](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/settings-usage.webp)

**Changes** · light then dark

![Changes](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/web-narrow-diff.webp)

**Command palette** · light then dark

![Command palette](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/web-narrow-palette.webp)

**Plan** · light then dark

![Plan](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/web-narrow-plan.webp)

**Pull requests** · light then dark

![Pull requests](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/web-narrow-pull-requests.webp)

**Settings** · light then dark

![Settings](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/web-narrow-settings.webp)

**Terminal** · light then dark

![Terminal](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/web-narrow-terminal.webp)

**Thread** · light then dark

![Thread](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/web-narrow-thread.webp)

**Workspace** · light then dark

![Workspace](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/web-narrow-workspace.webp)

**Web review files** · light

![Web review files](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/mobile-web/web-review-files.webp)

</details>

<details><summary>Desktop web (38 views)</summary>

**Sign in to the host** · light then dark

![Sign in to the host](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/browser-sign-in.webp)

**Settings acp custom** · light

![Settings acp custom](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-acp-custom.webp)

**Settings acp marketplace** · light

![Settings acp marketplace](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-acp-marketplace.webp)

**Settings add git platform** · light

![Settings add git platform](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-add-git-platform.webp)

**Settings archived** · light

![Settings archived](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-archived.webp)

**Settings browse plugins codex** · dark

![Settings browse plugins codex](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-browse-plugins-codex.webp)

**Settings browse plugins grok** · dark

![Settings browse plugins grok](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-browse-plugins-grok.webp)

**Settings collaboration** · light

![Settings collaboration](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-collaboration.webp)

**Settings computer use** · light

![Settings computer use](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-computer-use.webp)

**Settings control** · light

![Settings control](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-control.webp)

**Settings device revoke** · dark

![Settings device revoke](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-device-revoke.webp)

**Settings edit collaboration** · light

![Settings edit collaboration](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-edit-collaboration.webp)

**Settings general** · light

![Settings general](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-general.webp)

**Settings git host** · light

![Settings git host](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-git-host.webp)

**Settings git platforms** · light

![Settings git platforms](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-git-platforms.webp)

**Settings group device revoke** · dark

![Settings group device revoke](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-group-device-revoke.webp)

**Settings harness account** · light

![Settings harness account](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-harness-account.webp)

**Settings harness install** · light

![Settings harness install](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-harness-install.webp)

**Settings harnesses** · light

![Settings harnesses](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-harnesses.webp)

**Settings host managed** · light

![Settings host managed](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-host-managed.webp)

**Settings model guide** · light

![Settings model guide](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-model-guide.webp)

**Settings new collaboration** · light

![Settings new collaboration](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-new-collaboration.webp)

**Settings plugins** · light

![Settings plugins](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-plugins.webp)

**Settings plugins antigravity** · dark

![Settings plugins antigravity](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-plugins-antigravity.webp)

**Settings plugins codex** · dark

![Settings plugins codex](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-plugins-codex.webp)

**Settings plugins grok** · dark

![Settings plugins grok](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-plugins-grok.webp)

**Settings plugins opencode** · dark

![Settings plugins opencode](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-plugins-opencode.webp)

**Settings plugins pi** · dark

![Settings plugins pi](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-plugins-pi.webp)

**Settings project thread rules** · light

![Settings project thread rules](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-project-thread-rules.webp)

**Settings remote** · light

![Settings remote](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-remote.webp)

**Settings threads** · light

![Settings threads](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-threads.webp)

**Settings usage** · light

![Settings usage](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/settings-usage.webp)

**Web review approve** · light then dark

![Web review approve](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/web-review-approve.webp)

**Web review conversation** · light then dark

![Web review conversation](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/web-review-conversation.webp)

**Web review files** · light then dark

![Web review files](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/web-review-files.webp)

**Web review labels** · light then dark

![Web review labels](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/web-review-labels.webp)

**Web review reviewers** · light then dark

![Web review reviewers](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/web-review-reviewers.webp)

**Web review summary** · light then dark

![Web review summary](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/desktop-web/web-review-summary.webp)

</details>

<details><summary>Linux Wayland desktop (1 views)</summary>

**Preview** · light then dark

![Preview](https://raw.githubusercontent.com/jiayuqi7813/tcode/bbd3bf4a1faeded905321c5e42c37530e9de8171/docs/fuju-comparison/pr-images/linux-wayland/preview.webp)

</details>

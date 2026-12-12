# Screenshot gallery

403 state/theme pairs have both full-size frames. 0 entries in this gallery’s capture list lack one or both frames. Additional dialogs and conditional views are tracked in the [interaction inventory](interaction-coverage.md). Changed pixels and mean absolute per-channel error compare the original and Fuju PNGs at their captured size.

6 pairs have identical RGB pixels. Across the captured pairs, the fraction of pixel locations that differ ranges from 0.00% to 80.05%.

[Linux desktop](#linux-desktop) · [Linux compact window](#linux-compact-window) · [Mobile web](#mobile-web) · [Desktop web](#desktop-web) · [Linux Wayland desktop](#linux-wayland-desktop)

| Surface | Theme | Paired states | Awaiting one or both images |
| --- | --- | ---: | ---: |
| Linux desktop | light | 115 | 0 |
| Linux desktop | dark | 112 | 0 |
| Linux compact window | light | 42 | 0 |
| Linux compact window | dark | 42 | 0 |
| Mobile web | light | 23 | 0 |
| Mobile web | dark | 22 | 0 |
| Desktop web | light | 29 | 0 |
| Desktop web | dark | 16 | 0 |
| Linux Wayland desktop | light | 1 | 0 |
| Linux Wayland desktop | dark | 1 | 0 |

### Largest measured differences

| Surface, theme and state | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Mobile web, light, settings-harness-install | [Original](mobile-web/light/gpui/settings-harness-install.png) | [Fuju](mobile-web/light/fuju/settings-harness-install.png) | 40.03% | 11.04 |
| Linux compact window, light, settings-harnesses | [Original](linux-compact/light/gpui/settings-harnesses.png) | [Fuju](linux-compact/light/fuju/settings-harnesses.png) | 40.53% | 10.73 |
| Desktop web, dark, web-review-approve | [Original](desktop-web/dark/gpui/web-review-approve.png) | [Fuju](desktop-web/dark/fuju/web-review-approve.png) | 56.66% | 8.77 |
| Desktop web, dark, web-review-summary | [Original](desktop-web/dark/gpui/web-review-summary.png) | [Fuju](desktop-web/dark/fuju/web-review-summary.png) | 56.64% | 8.74 |
| Desktop web, light, web-review-approve | [Original](desktop-web/light/gpui/web-review-approve.png) | [Fuju](desktop-web/light/fuju/web-review-approve.png) | 61.23% | 8.61 |

## Linux desktop

### Light

#### Workspace

[![Workspace 1, light, original and Fuju](contact-sheets/linux-x11-light-workspace-1.jpg)](contact-sheets/linux-x11-light-workspace-1.jpg)

[![Workspace 2, light, original and Fuju](contact-sheets/linux-x11-light-workspace-2.jpg)](contact-sheets/linux-x11-light-workspace-2.jpg)

[![Workspace 3, light, original and Fuju](contact-sheets/linux-x11-light-workspace-3.jpg)](contact-sheets/linux-x11-light-workspace-3.jpg)

[![Workspace 4, light, original and Fuju](contact-sheets/linux-x11-light-workspace-4.jpg)](contact-sheets/linux-x11-light-workspace-4.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Populated conversation | [Original](linux-x11/light/gpui/chat.png) | [Fuju](linux-x11/light/fuju/chat.png) | 6.39% | 0.55 |
| Conversation with linked work | [Original](linux-x11/light/gpui/chat-linked.png) | [Fuju](linux-x11/light/fuju/chat-linked.png) | 11.27% | 3.66 |
| Eight activity cards (1500 × 1000) | [Original](linux-x11/light/gpui/workspace-activity.png) | [Fuju](linux-x11/light/fuju/workspace-activity.png) | 12.21% | 3.85 |
| Existing empty thread | [Original](linux-x11/light/gpui/empty.png) | [Fuju](linux-x11/light/fuju/empty.png) | 6.12% | 1.13 |
| Welcome | [Original](linux-x11/light/gpui/empty-no-project.png) | [Fuju](linux-x11/light/fuju/empty-no-project.png) | 12.18% | 1.36 |
| New thread | [Original](linux-x11/light/gpui/draft.png) | [Fuju](linux-x11/light/fuju/draft.png) | 14.49% | 2.34 |
| Question | [Original](linux-x11/light/gpui/question.png) | [Fuju](linux-x11/light/fuju/question.png) | 12.93% | 3.88 |
| Expanded work log | [Original](linux-x11/light/gpui/worklog-expanded.png) | [Fuju](linux-x11/light/fuju/worklog-expanded.png) | 5.96% | 1.41 |
| Queued messages | [Original](linux-x11/light/gpui/queue.png) | [Fuju](linux-x11/light/fuju/queue.png) | 9.42% | 3.39 |
| Work log | [Original](linux-x11/light/gpui/worklog.png) | [Fuju](linux-x11/light/fuju/worklog.png) | 12.08% | 3.95 |
| Approval | [Original](linux-x11/light/gpui/approval.png) | [Fuju](linux-x11/light/fuju/approval.png) | 11.30% | 1.99 |
| Markdown | [Original](linux-x11/light/gpui/markdown.png) | [Fuju](linux-x11/light/fuju/markdown.png) | 7.15% | 0.66 |
| Command palette | [Original](linux-x11/light/gpui/palette.png) | [Fuju](linux-x11/light/fuju/palette.png) | 22.12% | 0.69 |
| Grouped sidebar | [Original](linux-x11/light/gpui/sidebar-grouped.png) | [Fuju](linux-x11/light/fuju/sidebar-grouped.png) | 8.44% | 2.79 |
| Flat sidebar | [Original](linux-x11/light/gpui/sidebar-flat.png) | [Fuju](linux-x11/light/fuju/sidebar-flat.png) | 6.12% | 3.06 |
| Collapsed sidebar | [Original](linux-x11/light/gpui/sidebar-collapsed.png) | [Fuju](linux-x11/light/fuju/sidebar-collapsed.png) | 5.05% | 2.43 |
| Settled threads folded | [Original](linux-x11/light/gpui/sidebar-settled-folded.png) | [Fuju](linux-x11/light/fuju/sidebar-settled-folded.png) | 5.75% | 2.68 |
| Project folded | [Original](linux-x11/light/gpui/sidebar-project-folded.png) | [Fuju](linux-x11/light/fuju/sidebar-project-folded.png) | 5.33% | 2.62 |
| Split right | [Original](linux-x11/light/gpui/panes-columns.png) | [Fuju](linux-x11/light/fuju/panes-columns.png) | 8.55% | 3.07 |
| Split down | [Original](linux-x11/light/gpui/panes-rows.png) | [Fuju](linux-x11/light/fuju/panes-rows.png) | 13.10% | 3.30 |
| Model menu | [Original](linux-x11/light/gpui/composer-models.png) | [Fuju](linux-x11/light/fuju/composer-models.png) | 16.96% | 2.44 |
| Permission menu | [Original](linux-x11/light/gpui/composer-permissions.png) | [Fuju](linux-x11/light/fuju/composer-permissions.png) | 17.87% | 4.17 |
| Project menu | [Original](linux-x11/light/gpui/project-menu.png) | [Fuju](linux-x11/light/fuju/project-menu.png) | 23.52% | 4.10 |

#### Machines

[![Machines 1, light, original and Fuju](contact-sheets/linux-x11-light-machines-1.jpg)](contact-sheets/linux-x11-light-machines-1.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Machines | [Original](linux-x11/light/gpui/machines.png) | [Fuju](linux-x11/light/fuju/machines.png) | 12.58% | 1.80 |
| Pairing form | [Original](linux-x11/light/gpui/pair.png) | [Fuju](linux-x11/light/fuju/pair.png) | 10.76% | 1.94 |
| Saved two-machine group | [Original](linux-x11/light/gpui/machines-saved-group.png) | [Fuju](linux-x11/light/fuju/machines-saved-group.png) | 21.73% | 2.92 |
| Group workspace | [Original](linux-x11/light/gpui/sidebar-machine-group.png) | [Fuju](linux-x11/light/fuju/sidebar-machine-group.png) | 7.57% | 0.45 |

#### Tools

[![Tools 1, light, original and Fuju](contact-sheets/linux-x11-light-tools-1.jpg)](contact-sheets/linux-x11-light-tools-1.jpg)

[![Tools 2, light, original and Fuju](contact-sheets/linux-x11-light-tools-2.jpg)](contact-sheets/linux-x11-light-tools-2.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Changes | [Original](linux-x11/light/gpui/diff.png) | [Fuju](linux-x11/light/fuju/diff.png) | 12.88% | 3.66 |
| Expanded changes | [Original](linux-x11/light/gpui/diff-expanded.png) | [Fuju](linux-x11/light/fuju/diff-expanded.png) | 8.04% | 1.56 |
| Commit dialog | [Original](linux-x11/light/gpui/git-commit.png) | [Fuju](linux-x11/light/fuju/git-commit.png) | 21.78% | 3.30 |
| Plan | [Original](linux-x11/light/gpui/plan.png) | [Fuju](linux-x11/light/fuju/plan.png) | 5.28% | 2.88 |
| Plan with linked work | [Original](linux-x11/light/gpui/plan-linked.png) | [Fuju](linux-x11/light/fuju/plan-linked.png) | 6.96% | 2.77 |
| Changes with linked work | [Original](linux-x11/light/gpui/diff-linked.png) | [Fuju](linux-x11/light/fuju/diff-linked.png) | 14.09% | 3.63 |
| Terminal | [Original](linux-x11/light/gpui/terminal.png) | [Fuju](linux-x11/light/fuju/terminal.png) | 8.43% | 3.51 |
| Subagents | [Original](linux-x11/light/gpui/agents.png) | [Fuju](linux-x11/light/fuju/agents.png) | 8.05% | 2.72 |
| Pull requests | [Original](linux-x11/light/gpui/pull-requests.png) | [Fuju](linux-x11/light/fuju/pull-requests.png) | 6.27% | 3.44 |
| Linked pull requests | [Original](linux-x11/light/gpui/pull-requests-linked.png) | [Fuju](linux-x11/light/fuju/pull-requests-linked.png) | 7.12% | 2.93 |
| Pull request detail | [Original](linux-x11/light/gpui/pull-request-detail.png) | [Fuju](linux-x11/light/fuju/pull-request-detail.png) | 8.33% | 3.51 |
| Preview | [Original](linux-x11/light/gpui/preview.png) | [Fuju](linux-x11/light/fuju/preview.png) | 9.79% | 3.31 |

#### Settings

[![Settings 1, light, original and Fuju](contact-sheets/linux-x11-light-settings-1.jpg)](contact-sheets/linux-x11-light-settings-1.jpg)

[![Settings 2, light, original and Fuju](contact-sheets/linux-x11-light-settings-2.jpg)](contact-sheets/linux-x11-light-settings-2.jpg)

[![Settings 3, light, original and Fuju](contact-sheets/linux-x11-light-settings-3.jpg)](contact-sheets/linux-x11-light-settings-3.jpg)

[![Settings 4, light, original and Fuju](contact-sheets/linux-x11-light-settings-4.jpg)](contact-sheets/linux-x11-light-settings-4.jpg)

[![Settings 5, light, original and Fuju](contact-sheets/linux-x11-light-settings-5.jpg)](contact-sheets/linux-x11-light-settings-5.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| General | [Original](linux-x11/light/gpui/settings-general.png) | [Fuju](linux-x11/light/fuju/settings-general.png) | 7.07% | 1.66 |
| Remote | [Original](linux-x11/light/gpui/settings-remote.png) | [Fuju](linux-x11/light/fuju/settings-remote.png) | 4.72% | 0.78 |
| Shared spaces | [Original](linux-x11/light/gpui/settings-spaces.png) | [Fuju](linux-x11/light/fuju/settings-spaces.png) | 5.62% | 0.91 |
| Machine group | [Original](linux-x11/light/gpui/settings-group.png) | [Fuju](linux-x11/light/fuju/settings-group.png) | 5.63% | 0.91 |
| Traverse | [Original](linux-x11/light/gpui/settings-traverse.png) | [Fuju](linux-x11/light/fuju/settings-traverse.png) | 6.72% | 1.48 |
| Threads | [Original](linux-x11/light/gpui/settings-threads.png) | [Fuju](linux-x11/light/fuju/settings-threads.png) | 10.98% | 4.07 |
| Project thread rules | [Original](linux-x11/light/gpui/settings-project-thread-rules.png) | [Fuju](linux-x11/light/fuju/settings-project-thread-rules.png) | 29.56% | 5.40 |
| Control | [Original](linux-x11/light/gpui/settings-control.png) | [Fuju](linux-x11/light/fuju/settings-control.png) | 8.45% | 2.47 |
| Collaboration | [Original](linux-x11/light/gpui/settings-collaboration.png) | [Fuju](linux-x11/light/fuju/settings-collaboration.png) | 7.89% | 2.77 |
| Harnesses | [Original](linux-x11/light/gpui/settings-harnesses.png) | [Fuju](linux-x11/light/fuju/settings-harnesses.png) | 12.05% | 2.53 |
| Harness installation | [Original](linux-x11/light/gpui/settings-harness-install.png) | [Fuju](linux-x11/light/fuju/settings-harness-install.png) | 20.30% | 3.12 |
| Harness account | [Original](linux-x11/light/gpui/settings-harness-account.png) | [Fuju](linux-x11/light/fuju/settings-harness-account.png) | 19.81% | 3.05 |
| ACP marketplace | [Original](linux-x11/light/gpui/settings-acp-marketplace.png) | [Fuju](linux-x11/light/fuju/settings-acp-marketplace.png) | 15.36% | 1.25 |
| Git platforms | [Original](linux-x11/light/gpui/settings-git-platforms.png) | [Fuju](linux-x11/light/fuju/settings-git-platforms.png) | 7.62% | 2.39 |
| Connect a Git host | [Original](linux-x11/light/gpui/settings-git-host.png) | [Fuju](linux-x11/light/fuju/settings-git-host.png) | 14.94% | 2.36 |
| Paused Forgejo host | [Original](linux-x11/light/gpui/settings-host-managed.png) | [Fuju](linux-x11/light/fuju/settings-host-managed.png) | 18.79% | 3.70 |
| Add Git platform | [Original](linux-x11/light/gpui/settings-add-git-platform.png) | [Fuju](linux-x11/light/fuju/settings-add-git-platform.png) | 17.14% | 2.98 |
| Usage | [Original](linux-x11/light/gpui/settings-usage.png) | [Fuju](linux-x11/light/fuju/settings-usage.png) | 10.27% | 2.02 |
| Plugins | [Original](linux-x11/light/gpui/settings-plugins.png) | [Fuju](linux-x11/light/fuju/settings-plugins.png) | 15.15% | 3.26 |
| Archived threads | [Original](linux-x11/light/gpui/settings-archived.png) | [Fuju](linux-x11/light/fuju/settings-archived.png) | 3.44% | 0.57 |
| New collaboration | [Original](linux-x11/light/gpui/settings-new-collaboration.png) | [Fuju](linux-x11/light/fuju/settings-new-collaboration.png) | 19.09% | 5.12 |
| Edit a collaboration | [Original](linux-x11/light/gpui/settings-edit-collaboration.png) | [Fuju](linux-x11/light/fuju/settings-edit-collaboration.png) | 20.46% | 4.46 |
| Collaboration model guide | [Original](linux-x11/light/gpui/settings-model-guide.png) | [Fuju](linux-x11/light/fuju/settings-model-guide.png) | 15.31% | 2.19 |
| Plugin catalog | [Original](linux-x11/light/gpui/settings-browse-plugins.png) | [Fuju](linux-x11/light/fuju/settings-browse-plugins.png) | 7.40% | 1.24 |
| Custom ACP harness | [Original](linux-x11/light/gpui/settings-acp-custom.png) | [Fuju](linux-x11/light/fuju/settings-acp-custom.png) | 15.30% | 1.30 |
| Computer use | [Original](linux-x11/light/gpui/settings-computer-use.png) | [Fuju](linux-x11/light/fuju/settings-computer-use.png) | 6.81% | 2.01 |
| Preview | [Original](linux-x11/light/gpui/settings-preview.png) | [Fuju](linux-x11/light/fuju/settings-preview.png) | 5.53% | 1.26 |
| Maintenance | [Original](linux-x11/light/gpui/settings-maintenance.png) | [Fuju](linux-x11/light/fuju/settings-maintenance.png) | 7.34% | 2.29 |

#### Dialogs

[![Dialogs 1, light, original and Fuju](contact-sheets/linux-x11-light-dialogs-1.jpg)](contact-sheets/linux-x11-light-dialogs-1.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Legacy migration in progress | [Original](linux-x11/light/gpui/migration-progress.png) | [Fuju](linux-x11/light/fuju/migration-progress.png) | 8.07% | 1.26 |
| Legacy migration failure | [Original](linux-x11/light/gpui/migration-failure.png) | [Fuju](linux-x11/light/fuju/migration-failure.png) | 8.14% | 1.43 |
| Archive confirmation | [Original](linux-x11/light/gpui/archive-confirmation.png) | [Fuju](linux-x11/light/fuju/archive-confirmation.png) | 9.30% | 2.22 |
| Restore defaults confirmation | [Original](linux-x11/light/gpui/settings-restore-confirmation.png) | [Fuju](linux-x11/light/fuju/settings-restore-confirmation.png) | 12.60% | 1.74 |

#### Additional states

[![Additional states 1, light, original and Fuju](contact-sheets/linux-x11-light-additional-states-1.jpg)](contact-sheets/linux-x11-light-additional-states-1.jpg)

[![Additional states 2, light, original and Fuju](contact-sheets/linux-x11-light-additional-states-2.jpg)](contact-sheets/linux-x11-light-additional-states-2.jpg)

[![Additional states 3, light, original and Fuju](contact-sheets/linux-x11-light-additional-states-3.jpg)](contact-sheets/linux-x11-light-additional-states-3.jpg)

[![Additional states 4, light, original and Fuju](contact-sheets/linux-x11-light-additional-states-4.jpg)](contact-sheets/linux-x11-light-additional-states-4.jpg)

[![Additional states 5, light, original and Fuju](contact-sheets/linux-x11-light-additional-states-5.jpg)](contact-sheets/linux-x11-light-additional-states-5.jpg)

[![Additional states 6, light, original and Fuju](contact-sheets/linux-x11-light-additional-states-6.jpg)](contact-sheets/linux-x11-light-additional-states-6.jpg)

[![Additional states 7, light, original and Fuju](contact-sheets/linux-x11-light-additional-states-7.jpg)](contact-sheets/linux-x11-light-additional-states-7.jpg)

[![Additional states 8, light, original and Fuju](contact-sheets/linux-x11-light-additional-states-8.jpg)](contact-sheets/linux-x11-light-additional-states-8.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Composer branches | [Original](linux-x11/light/gpui/composer-branches.png) | [Fuju](linux-x11/light/fuju/composer-branches.png) | 6.65% | 1.81 |
| Composer context observed | [Original](linux-x11/light/gpui/composer-context-observed.png) | [Fuju](linux-x11/light/fuju/composer-context-observed.png) | 19.83% | 3.92 |
| Composer context window | [Original](linux-x11/light/gpui/composer-context-window.png) | [Fuju](linux-x11/light/fuju/composer-context-window.png) | 17.53% | 4.46 |
| Composer file mentions | [Original](linux-x11/light/gpui/composer-file-mentions.png) | [Fuju](linux-x11/light/fuju/composer-file-mentions.png) | 17.44% | 4.43 |
| Composer slash commands | [Original](linux-x11/light/gpui/composer-slash-commands.png) | [Fuju](linux-x11/light/fuju/composer-slash-commands.png) | 18.61% | 4.98 |
| Composer workspace picker | [Original](linux-x11/light/gpui/composer-workspace-picker.png) | [Fuju](linux-x11/light/fuju/composer-workspace-picker.png) | 9.35% | 1.96 |
| Composer worktree base | [Original](linux-x11/light/gpui/composer-worktree-base.png) | [Fuju](linux-x11/light/fuju/composer-worktree-base.png) | 9.62% | 2.01 |
| Draft project filter | [Original](linux-x11/light/gpui/draft-project-filter.png) | [Fuju](linux-x11/light/fuju/draft-project-filter.png) | 21.06% | 0.70 |
| Draft project no matches | [Original](linux-x11/light/gpui/draft-project-no-matches.png) | [Fuju](linux-x11/light/fuju/draft-project-no-matches.png) | 21.10% | 0.74 |
| Draft project picker | [Original](linux-x11/light/gpui/draft-project-picker.png) | [Fuju](linux-x11/light/fuju/draft-project-picker.png) | 21.14% | 0.72 |
| Header agent tools | [Original](linux-x11/light/gpui/header-agent-tools.png) | [Fuju](linux-x11/light/fuju/header-agent-tools.png) | 10.89% | 0.84 |
| Header git menu | [Original](linux-x11/light/gpui/header-git-menu.png) | [Fuju](linux-x11/light/fuju/header-git-menu.png) | 12.82% | 3.17 |
| Header open menu | [Original](linux-x11/light/gpui/header-open-menu.png) | [Fuju](linux-x11/light/fuju/header-open-menu.png) | 11.16% | 3.23 |
| Header title menu | [Original](linux-x11/light/gpui/header-title-menu.png) | [Fuju](linux-x11/light/fuju/header-title-menu.png) | 24.55% | 2.60 |
| Image viewer | [Original](linux-x11/light/gpui/image-viewer.png) | [Fuju](linux-x11/light/fuju/image-viewer.png) | 4.14% | 1.06 |
| Pane menu | [Original](linux-x11/light/gpui/pane-menu.png) | [Fuju](linux-x11/light/fuju/pane-menu.png) | 15.31% | 3.99 |
| Pr link dialog | [Original](linux-x11/light/gpui/pr-link-dialog.png) | [Fuju](linux-x11/light/fuju/pr-link-dialog.png) | 16.40% | 3.68 |
| Pr link empty | [Original](linux-x11/light/gpui/pr-link-empty.png) | [Fuju](linux-x11/light/fuju/pr-link-empty.png) | 14.85% | 3.03 |
| Pr link invalid | [Original](linux-x11/light/gpui/pr-link-invalid.png) | [Fuju](linux-x11/light/fuju/pr-link-invalid.png) | 12.41% | 2.93 |
| Project add | [Original](linux-x11/light/gpui/project-add.png) | [Fuju](linux-x11/light/fuju/project-add.png) | 12.00% | 1.02 |
| Project add create | [Original](linux-x11/light/gpui/project-add-create.png) | [Fuju](linux-x11/light/fuju/project-add-create.png) | 16.40% | 1.46 |
| Project add filter | [Original](linux-x11/light/gpui/project-add-filter.png) | [Fuju](linux-x11/light/fuju/project-add-filter.png) | 16.31% | 1.38 |
| Project add folder | [Original](linux-x11/light/gpui/project-add-folder.png) | [Fuju](linux-x11/light/fuju/project-add-folder.png) | 15.55% | 1.21 |
| Project archive all | [Original](linux-x11/light/gpui/project-archive-all.png) | [Fuju](linux-x11/light/fuju/project-archive-all.png) | 10.74% | 2.79 |
| Project change path | [Original](linux-x11/light/gpui/project-change-path.png) | [Fuju](linux-x11/light/fuju/project-change-path.png) | 13.85% | 2.80 |
| Project change path invalid | [Original](linux-x11/light/gpui/project-change-path-invalid.png) | [Fuju](linux-x11/light/fuju/project-change-path-invalid.png) | 16.86% | 2.81 |
| Project change path move | [Original](linux-x11/light/gpui/project-change-path-move.png) | [Fuju](linux-x11/light/fuju/project-change-path-move.png) | 13.84% | 2.81 |
| Project icon | [Original](linux-x11/light/gpui/project-icon.png) | [Fuju](linux-x11/light/fuju/project-icon.png) | 12.93% | 1.20 |
| Project remove | [Original](linux-x11/light/gpui/project-remove.png) | [Fuju](linux-x11/light/fuju/project-remove.png) | 11.05% | 2.83 |
| Settings acp custom arguments | [Original](linux-x11/light/gpui/settings-acp-custom-arguments.png) | [Fuju](linux-x11/light/fuju/settings-acp-custom-arguments.png) | 15.35% | 1.34 |
| Settings decision models | [Original](linux-x11/light/gpui/settings-decision-models.png) | [Fuju](linux-x11/light/fuju/settings-decision-models.png) | 27.26% | 4.51 |
| Settings harness acp installed | [Original](linux-x11/light/gpui/settings-harness-acp-installed.png) | [Fuju](linux-x11/light/fuju/settings-harness-acp-installed.png) | 19.75% | 2.31 |
| Settings harness acp remove | [Original](linux-x11/light/gpui/settings-harness-acp-remove.png) | [Fuju](linux-x11/light/fuju/settings-harness-acp-remove.png) | 22.57% | 1.65 |
| Settings harness add account | [Original](linux-x11/light/gpui/settings-harness-add-account.png) | [Fuju](linux-x11/light/fuju/settings-harness-add-account.png) | 17.73% | 1.72 |
| Settings harness permissions | [Original](linux-x11/light/gpui/settings-harness-permissions.png) | [Fuju](linux-x11/light/fuju/settings-harness-permissions.png) | 29.12% | 3.86 |
| Settings harness profile | [Original](linux-x11/light/gpui/settings-harness-profile.png) | [Fuju](linux-x11/light/fuju/settings-harness-profile.png) | 14.95% | 2.21 |
| Settings model guide empty | [Original](linux-x11/light/gpui/settings-model-guide-empty.png) | [Fuju](linux-x11/light/fuju/settings-model-guide-empty.png) | 28.75% | 3.63 |
| Thread delete | [Original](linux-x11/light/gpui/thread-delete.png) | [Fuju](linux-x11/light/fuju/thread-delete.png) | 11.03% | 3.00 |
| Thread export | [Original](linux-x11/light/gpui/thread-export.png) | [Fuju](linux-x11/light/fuju/thread-export.png) | 14.50% | 2.70 |
| Thread menu | [Original](linux-x11/light/gpui/thread-menu.png) | [Fuju](linux-x11/light/fuju/thread-menu.png) | 9.57% | 2.74 |
| Thread move | [Original](linux-x11/light/gpui/thread-move.png) | [Fuju](linux-x11/light/fuju/thread-move.png) | 14.69% | 4.80 |
| Thread move selected | [Original](linux-x11/light/gpui/thread-move-selected.png) | [Fuju](linux-x11/light/fuju/thread-move-selected.png) | 14.70% | 4.39 |
| Thread move targets | [Original](linux-x11/light/gpui/thread-move-targets.png) | [Fuju](linux-x11/light/fuju/thread-move-targets.png) | 14.07% | 4.20 |
| Thread rename | [Original](linux-x11/light/gpui/thread-rename.png) | [Fuju](linux-x11/light/fuju/thread-rename.png) | 6.61% | 2.54 |

### Dark

#### Workspace

[![Workspace 1, dark, original and Fuju](contact-sheets/linux-x11-dark-workspace-1.jpg)](contact-sheets/linux-x11-dark-workspace-1.jpg)

[![Workspace 2, dark, original and Fuju](contact-sheets/linux-x11-dark-workspace-2.jpg)](contact-sheets/linux-x11-dark-workspace-2.jpg)

[![Workspace 3, dark, original and Fuju](contact-sheets/linux-x11-dark-workspace-3.jpg)](contact-sheets/linux-x11-dark-workspace-3.jpg)

[![Workspace 4, dark, original and Fuju](contact-sheets/linux-x11-dark-workspace-4.jpg)](contact-sheets/linux-x11-dark-workspace-4.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Populated conversation | [Original](linux-x11/dark/gpui/chat.png) | [Fuju](linux-x11/dark/fuju/chat.png) | 4.32% | 0.60 |
| Conversation with linked work | [Original](linux-x11/dark/gpui/chat-linked.png) | [Fuju](linux-x11/dark/fuju/chat-linked.png) | 9.01% | 3.86 |
| Eight activity cards (1500 × 1000) | [Original](linux-x11/dark/gpui/workspace-activity.png) | [Fuju](linux-x11/dark/fuju/workspace-activity.png) | 14.31% | 4.17 |
| Existing empty thread | [Original](linux-x11/dark/gpui/empty.png) | [Fuju](linux-x11/dark/fuju/empty.png) | 4.09% | 1.10 |
| Welcome | [Original](linux-x11/dark/gpui/empty-no-project.png) | [Fuju](linux-x11/dark/fuju/empty-no-project.png) | 9.17% | 1.29 |
| New thread | [Original](linux-x11/dark/gpui/draft.png) | [Fuju](linux-x11/dark/fuju/draft.png) | 11.04% | 2.04 |
| Question | [Original](linux-x11/dark/gpui/question.png) | [Fuju](linux-x11/dark/fuju/question.png) | 11.05% | 4.06 |
| Expanded work log | [Original](linux-x11/dark/gpui/worklog-expanded.png) | [Fuju](linux-x11/dark/fuju/worklog-expanded.png) | 11.64% | 1.39 |
| Queued messages | [Original](linux-x11/dark/gpui/queue.png) | [Fuju](linux-x11/dark/fuju/queue.png) | 7.44% | 3.61 |
| Work log | [Original](linux-x11/dark/gpui/worklog.png) | [Fuju](linux-x11/dark/fuju/worklog.png) | 16.20% | 4.14 |
| Approval | [Original](linux-x11/dark/gpui/approval.png) | [Fuju](linux-x11/dark/fuju/approval.png) | 8.55% | 3.38 |
| Markdown | [Original](linux-x11/dark/gpui/markdown.png) | [Fuju](linux-x11/dark/fuju/markdown.png) | 9.80% | 0.84 |
| Command palette | [Original](linux-x11/dark/gpui/palette.png) | [Fuju](linux-x11/dark/fuju/palette.png) | 5.60% | 0.32 |
| Grouped sidebar | [Original](linux-x11/dark/gpui/sidebar-grouped.png) | [Fuju](linux-x11/dark/fuju/sidebar-grouped.png) | 6.46% | 2.88 |
| Flat sidebar | [Original](linux-x11/dark/gpui/sidebar-flat.png) | [Fuju](linux-x11/dark/fuju/sidebar-flat.png) | 5.65% | 3.24 |
| Collapsed sidebar | [Original](linux-x11/dark/gpui/sidebar-collapsed.png) | [Fuju](linux-x11/dark/fuju/sidebar-collapsed.png) | 4.58% | 2.61 |
| Settled threads folded | [Original](linux-x11/dark/gpui/sidebar-settled-folded.png) | [Fuju](linux-x11/dark/fuju/sidebar-settled-folded.png) | 5.28% | 2.87 |
| Project folded | [Original](linux-x11/dark/gpui/sidebar-project-folded.png) | [Fuju](linux-x11/dark/fuju/sidebar-project-folded.png) | 4.85% | 2.81 |
| Split right | [Original](linux-x11/dark/gpui/panes-columns.png) | [Fuju](linux-x11/dark/fuju/panes-columns.png) | 7.70% | 3.32 |
| Split down | [Original](linux-x11/dark/gpui/panes-rows.png) | [Fuju](linux-x11/dark/fuju/panes-rows.png) | 10.29% | 3.41 |
| Model menu | [Original](linux-x11/dark/gpui/composer-models.png) | [Fuju](linux-x11/dark/fuju/composer-models.png) | 10.16% | 1.95 |
| Permission menu | [Original](linux-x11/dark/gpui/composer-permissions.png) | [Fuju](linux-x11/dark/fuju/composer-permissions.png) | 12.21% | 3.88 |
| Project menu | [Original](linux-x11/dark/gpui/project-menu.png) | [Fuju](linux-x11/dark/fuju/project-menu.png) | 17.31% | 3.86 |

#### Machines

[![Machines 1, dark, original and Fuju](contact-sheets/linux-x11-dark-machines-1.jpg)](contact-sheets/linux-x11-dark-machines-1.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Machines | [Original](linux-x11/dark/gpui/machines.png) | [Fuju](linux-x11/dark/fuju/machines.png) | 8.84% | 1.59 |
| Pairing form | [Original](linux-x11/dark/gpui/pair.png) | [Fuju](linux-x11/dark/fuju/pair.png) | 8.52% | 2.07 |
| Saved two-machine group | [Original](linux-x11/dark/gpui/machines-saved-group.png) | [Fuju](linux-x11/dark/fuju/machines-saved-group.png) | 18.65% | 3.09 |
| Group workspace | [Original](linux-x11/dark/gpui/sidebar-machine-group.png) | [Fuju](linux-x11/dark/fuju/sidebar-machine-group.png) | 7.32% | 0.46 |

#### Tools

[![Tools 1, dark, original and Fuju](contact-sheets/linux-x11-dark-tools-1.jpg)](contact-sheets/linux-x11-dark-tools-1.jpg)

[![Tools 2, dark, original and Fuju](contact-sheets/linux-x11-dark-tools-2.jpg)](contact-sheets/linux-x11-dark-tools-2.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Changes | [Original](linux-x11/dark/gpui/diff.png) | [Fuju](linux-x11/dark/fuju/diff.png) | 8.84% | 3.60 |
| Expanded changes | [Original](linux-x11/dark/gpui/diff-expanded.png) | [Fuju](linux-x11/dark/fuju/diff-expanded.png) | 8.04% | 1.49 |
| Commit dialog | [Original](linux-x11/dark/gpui/git-commit.png) | [Fuju](linux-x11/dark/fuju/git-commit.png) | 16.98% | 2.68 |
| Plan | [Original](linux-x11/dark/gpui/plan.png) | [Fuju](linux-x11/dark/fuju/plan.png) | 5.09% | 3.04 |
| Plan with linked work | [Original](linux-x11/dark/gpui/plan-linked.png) | [Fuju](linux-x11/dark/fuju/plan-linked.png) | 6.62% | 3.10 |
| Changes with linked work | [Original](linux-x11/dark/gpui/diff-linked.png) | [Fuju](linux-x11/dark/fuju/diff-linked.png) | 13.13% | 3.81 |
| Terminal | [Original](linux-x11/dark/gpui/terminal.png) | [Fuju](linux-x11/dark/fuju/terminal.png) | 8.14% | 3.68 |
| Subagents | [Original](linux-x11/dark/gpui/agents.png) | [Fuju](linux-x11/dark/fuju/agents.png) | 7.79% | 3.11 |
| Pull requests | [Original](linux-x11/dark/gpui/pull-requests.png) | [Fuju](linux-x11/dark/fuju/pull-requests.png) | 6.08% | 3.59 |
| Linked pull requests | [Original](linux-x11/dark/gpui/pull-requests-linked.png) | [Fuju](linux-x11/dark/fuju/pull-requests-linked.png) | 6.83% | 3.28 |
| Pull request detail | [Original](linux-x11/dark/gpui/pull-request-detail.png) | [Fuju](linux-x11/dark/fuju/pull-request-detail.png) | 8.71% | 4.02 |
| Preview | [Original](linux-x11/dark/gpui/preview.png) | [Fuju](linux-x11/dark/fuju/preview.png) | 6.75% | 3.56 |

#### Settings

[![Settings 1, dark, original and Fuju](contact-sheets/linux-x11-dark-settings-1.jpg)](contact-sheets/linux-x11-dark-settings-1.jpg)

[![Settings 2, dark, original and Fuju](contact-sheets/linux-x11-dark-settings-2.jpg)](contact-sheets/linux-x11-dark-settings-2.jpg)

[![Settings 3, dark, original and Fuju](contact-sheets/linux-x11-dark-settings-3.jpg)](contact-sheets/linux-x11-dark-settings-3.jpg)

[![Settings 4, dark, original and Fuju](contact-sheets/linux-x11-dark-settings-4.jpg)](contact-sheets/linux-x11-dark-settings-4.jpg)

[![Settings 5, dark, original and Fuju](contact-sheets/linux-x11-dark-settings-5.jpg)](contact-sheets/linux-x11-dark-settings-5.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| General | [Original](linux-x11/dark/gpui/settings-general.png) | [Fuju](linux-x11/dark/fuju/settings-general.png) | 5.12% | 1.56 |
| Remote | [Original](linux-x11/dark/gpui/settings-remote.png) | [Fuju](linux-x11/dark/fuju/settings-remote.png) | 3.00% | 0.81 |
| Shared spaces | [Original](linux-x11/dark/gpui/settings-spaces.png) | [Fuju](linux-x11/dark/fuju/settings-spaces.png) | 3.56% | 0.76 |
| Machine group | [Original](linux-x11/dark/gpui/settings-group.png) | [Fuju](linux-x11/dark/fuju/settings-group.png) | 3.56% | 0.77 |
| Traverse | [Original](linux-x11/dark/gpui/settings-traverse.png) | [Fuju](linux-x11/dark/fuju/settings-traverse.png) | 4.63% | 1.49 |
| Threads | [Original](linux-x11/dark/gpui/settings-threads.png) | [Fuju](linux-x11/dark/fuju/settings-threads.png) | 10.09% | 3.75 |
| Project thread rules | [Original](linux-x11/dark/gpui/settings-project-thread-rules.png) | [Fuju](linux-x11/dark/fuju/settings-project-thread-rules.png) | 26.74% | 4.16 |
| Control | [Original](linux-x11/dark/gpui/settings-control.png) | [Fuju](linux-x11/dark/fuju/settings-control.png) | 7.33% | 2.26 |
| Collaboration | [Original](linux-x11/dark/gpui/settings-collaboration.png) | [Fuju](linux-x11/dark/fuju/settings-collaboration.png) | 6.33% | 2.57 |
| Harnesses | [Original](linux-x11/dark/gpui/settings-harnesses.png) | [Fuju](linux-x11/dark/fuju/settings-harnesses.png) | 8.32% | 2.27 |
| Harness installation | [Original](linux-x11/dark/gpui/settings-harness-install.png) | [Fuju](linux-x11/dark/fuju/settings-harness-install.png) | 14.30% | 2.23 |
| Harness account | [Original](linux-x11/dark/gpui/settings-harness-account.png) | [Fuju](linux-x11/dark/fuju/settings-harness-account.png) | 14.72% | 2.08 |
| ACP marketplace | [Original](linux-x11/dark/gpui/settings-acp-marketplace.png) | [Fuju](linux-x11/dark/fuju/settings-acp-marketplace.png) | 10.28% | 0.82 |
| Git platforms | [Original](linux-x11/dark/gpui/settings-git-platforms.png) | [Fuju](linux-x11/dark/fuju/settings-git-platforms.png) | 5.68% | 2.04 |
| Connect a Git host | [Original](linux-x11/dark/gpui/settings-git-host.png) | [Fuju](linux-x11/dark/fuju/settings-git-host.png) | 10.62% | 1.83 |
| Paused Forgejo host | [Original](linux-x11/dark/gpui/settings-host-managed.png) | [Fuju](linux-x11/dark/fuju/settings-host-managed.png) | 13.69% | 2.78 |
| Add Git platform | [Original](linux-x11/dark/gpui/settings-add-git-platform.png) | [Fuju](linux-x11/dark/fuju/settings-add-git-platform.png) | 12.47% | 2.15 |
| Usage | [Original](linux-x11/dark/gpui/settings-usage.png) | [Fuju](linux-x11/dark/fuju/settings-usage.png) | 7.28% | 1.80 |
| Plugins | [Original](linux-x11/dark/gpui/settings-plugins.png) | [Fuju](linux-x11/dark/fuju/settings-plugins.png) | 9.99% | 3.03 |
| Archived threads | [Original](linux-x11/dark/gpui/settings-archived.png) | [Fuju](linux-x11/dark/fuju/settings-archived.png) | 1.84% | 0.60 |
| New collaboration | [Original](linux-x11/dark/gpui/settings-new-collaboration.png) | [Fuju](linux-x11/dark/fuju/settings-new-collaboration.png) | 12.80% | 4.94 |
| Edit a collaboration | [Original](linux-x11/dark/gpui/settings-edit-collaboration.png) | [Fuju](linux-x11/dark/fuju/settings-edit-collaboration.png) | 14.85% | 3.41 |
| Collaboration model guide | [Original](linux-x11/dark/gpui/settings-model-guide.png) | [Fuju](linux-x11/dark/fuju/settings-model-guide.png) | 10.71% | 1.70 |
| Plugin catalog | [Original](linux-x11/dark/gpui/settings-browse-plugins.png) | [Fuju](linux-x11/dark/fuju/settings-browse-plugins.png) | 7.05% | 1.64 |
| Custom ACP harness | [Original](linux-x11/dark/gpui/settings-acp-custom.png) | [Fuju](linux-x11/dark/fuju/settings-acp-custom.png) | 10.25% | 0.87 |
| Computer use | [Original](linux-x11/dark/gpui/settings-computer-use.png) | [Fuju](linux-x11/dark/fuju/settings-computer-use.png) | 5.38% | 1.92 |
| Preview | [Original](linux-x11/dark/gpui/settings-preview.png) | [Fuju](linux-x11/dark/fuju/settings-preview.png) | 3.74% | 1.22 |
| Maintenance | [Original](linux-x11/dark/gpui/settings-maintenance.png) | [Fuju](linux-x11/dark/fuju/settings-maintenance.png) | 5.36% | 2.03 |

#### Dialogs

[![Dialogs 1, dark, original and Fuju](contact-sheets/linux-x11-dark-dialogs-1.jpg)](contact-sheets/linux-x11-dark-dialogs-1.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Legacy migration in progress | [Original](linux-x11/dark/gpui/migration-progress.png) | [Fuju](linux-x11/dark/fuju/migration-progress.png) | 2.76% | 0.74 |
| Legacy migration failure | [Original](linux-x11/dark/gpui/migration-failure.png) | [Fuju](linux-x11/dark/fuju/migration-failure.png) | 2.83% | 0.87 |
| Archive confirmation | [Original](linux-x11/dark/gpui/archive-confirmation.png) | [Fuju](linux-x11/dark/fuju/archive-confirmation.png) | 5.39% | 1.71 |
| Restore defaults confirmation | [Original](linux-x11/dark/gpui/settings-restore-confirmation.png) | [Fuju](linux-x11/dark/fuju/settings-restore-confirmation.png) | 22.55% | 2.54 |

#### Additional states

[![Additional states 1, dark, original and Fuju](contact-sheets/linux-x11-dark-additional-states-1.jpg)](contact-sheets/linux-x11-dark-additional-states-1.jpg)

[![Additional states 2, dark, original and Fuju](contact-sheets/linux-x11-dark-additional-states-2.jpg)](contact-sheets/linux-x11-dark-additional-states-2.jpg)

[![Additional states 3, dark, original and Fuju](contact-sheets/linux-x11-dark-additional-states-3.jpg)](contact-sheets/linux-x11-dark-additional-states-3.jpg)

[![Additional states 4, dark, original and Fuju](contact-sheets/linux-x11-dark-additional-states-4.jpg)](contact-sheets/linux-x11-dark-additional-states-4.jpg)

[![Additional states 5, dark, original and Fuju](contact-sheets/linux-x11-dark-additional-states-5.jpg)](contact-sheets/linux-x11-dark-additional-states-5.jpg)

[![Additional states 6, dark, original and Fuju](contact-sheets/linux-x11-dark-additional-states-6.jpg)](contact-sheets/linux-x11-dark-additional-states-6.jpg)

[![Additional states 7, dark, original and Fuju](contact-sheets/linux-x11-dark-additional-states-7.jpg)](contact-sheets/linux-x11-dark-additional-states-7.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Composer branches | [Original](linux-x11/dark/gpui/composer-branches.png) | [Fuju](linux-x11/dark/fuju/composer-branches.png) | 5.05% | 2.17 |
| Composer context edit | [Original](linux-x11/dark/gpui/composer-context-edit.png) | [Fuju](linux-x11/dark/fuju/composer-context-edit.png) | 7.50% | 1.38 |
| Composer context observed | [Original](linux-x11/dark/gpui/composer-context-observed.png) | [Fuju](linux-x11/dark/fuju/composer-context-observed.png) | 15.28% | 4.20 |
| Composer context window | [Original](linux-x11/dark/gpui/composer-context-window.png) | [Fuju](linux-x11/dark/fuju/composer-context-window.png) | 8.66% | 2.65 |
| Composer file mentions | [Original](linux-x11/dark/gpui/composer-file-mentions.png) | [Fuju](linux-x11/dark/fuju/composer-file-mentions.png) | 9.53% | 2.90 |
| Composer workspace picker | [Original](linux-x11/dark/gpui/composer-workspace-picker.png) | [Fuju](linux-x11/dark/fuju/composer-workspace-picker.png) | 6.34% | 1.96 |
| Composer worktree base | [Original](linux-x11/dark/gpui/composer-worktree-base.png) | [Fuju](linux-x11/dark/fuju/composer-worktree-base.png) | 6.44% | 2.00 |
| Draft project filter | [Original](linux-x11/dark/gpui/draft-project-filter.png) | [Fuju](linux-x11/dark/fuju/draft-project-filter.png) | 5.04% | 0.32 |
| Draft project no matches | [Original](linux-x11/dark/gpui/draft-project-no-matches.png) | [Fuju](linux-x11/dark/fuju/draft-project-no-matches.png) | 5.10% | 0.35 |
| Draft project picker | [Original](linux-x11/dark/gpui/draft-project-picker.png) | [Fuju](linux-x11/dark/fuju/draft-project-picker.png) | 5.15% | 0.34 |
| Header agent tools | [Original](linux-x11/dark/gpui/header-agent-tools.png) | [Fuju](linux-x11/dark/fuju/header-agent-tools.png) | 7.75% | 0.66 |
| Header git menu | [Original](linux-x11/dark/gpui/header-git-menu.png) | [Fuju](linux-x11/dark/fuju/header-git-menu.png) | 10.05% | 3.42 |
| Header open menu | [Original](linux-x11/dark/gpui/header-open-menu.png) | [Fuju](linux-x11/dark/fuju/header-open-menu.png) | 8.60% | 3.35 |
| Header title menu | [Original](linux-x11/dark/gpui/header-title-menu.png) | [Fuju](linux-x11/dark/fuju/header-title-menu.png) | 17.96% | 2.01 |
| Image viewer | [Original](linux-x11/dark/gpui/image-viewer.png) | [Fuju](linux-x11/dark/fuju/image-viewer.png) | 3.59% | 0.78 |
| Pane menu | [Original](linux-x11/dark/gpui/pane-menu.png) | [Fuju](linux-x11/dark/fuju/pane-menu.png) | 12.45% | 4.18 |
| Pr link empty | [Original](linux-x11/dark/gpui/pr-link-empty.png) | [Fuju](linux-x11/dark/fuju/pr-link-empty.png) | 10.50% | 2.21 |
| Pr link invalid | [Original](linux-x11/dark/gpui/pr-link-invalid.png) | [Fuju](linux-x11/dark/fuju/pr-link-invalid.png) | 8.46% | 2.22 |
| Project add | [Original](linux-x11/dark/gpui/project-add.png) | [Fuju](linux-x11/dark/fuju/project-add.png) | 7.85% | 0.83 |
| Project add create | [Original](linux-x11/dark/gpui/project-add-create.png) | [Fuju](linux-x11/dark/fuju/project-add-create.png) | 11.64% | 1.08 |
| Project add filter | [Original](linux-x11/dark/gpui/project-add-filter.png) | [Fuju](linux-x11/dark/fuju/project-add-filter.png) | 11.41% | 1.06 |
| Project add folder | [Original](linux-x11/dark/gpui/project-add-folder.png) | [Fuju](linux-x11/dark/fuju/project-add-folder.png) | 10.66% | 0.92 |
| Project archive all | [Original](linux-x11/dark/gpui/project-archive-all.png) | [Fuju](linux-x11/dark/fuju/project-archive-all.png) | 7.24% | 2.12 |
| Project change path | [Original](linux-x11/dark/gpui/project-change-path.png) | [Fuju](linux-x11/dark/fuju/project-change-path.png) | 10.16% | 2.26 |
| Project change path invalid | [Original](linux-x11/dark/gpui/project-change-path-invalid.png) | [Fuju](linux-x11/dark/fuju/project-change-path-invalid.png) | 12.26% | 2.12 |
| Project change path move | [Original](linux-x11/dark/gpui/project-change-path-move.png) | [Fuju](linux-x11/dark/fuju/project-change-path-move.png) | 10.15% | 2.27 |
| Project icon | [Original](linux-x11/dark/gpui/project-icon.png) | [Fuju](linux-x11/dark/fuju/project-icon.png) | 9.20% | 0.92 |
| Project remove | [Original](linux-x11/dark/gpui/project-remove.png) | [Fuju](linux-x11/dark/fuju/project-remove.png) | 8.03% | 2.22 |
| Settings acp custom arguments | [Original](linux-x11/dark/gpui/settings-acp-custom-arguments.png) | [Fuju](linux-x11/dark/fuju/settings-acp-custom-arguments.png) | 10.35% | 0.94 |
| Settings decision models | [Original](linux-x11/dark/gpui/settings-decision-models.png) | [Fuju](linux-x11/dark/fuju/settings-decision-models.png) | 17.45% | 3.68 |
| Settings harness add account | [Original](linux-x11/dark/gpui/settings-harness-add-account.png) | [Fuju](linux-x11/dark/fuju/settings-harness-add-account.png) | 11.79% | 1.07 |
| Settings harness permissions | [Original](linux-x11/dark/gpui/settings-harness-permissions.png) | [Fuju](linux-x11/dark/fuju/settings-harness-permissions.png) | 20.22% | 2.59 |
| Settings harness profile | [Original](linux-x11/dark/gpui/settings-harness-profile.png) | [Fuju](linux-x11/dark/fuju/settings-harness-profile.png) | 11.02% | 1.32 |
| Settings model guide empty | [Original](linux-x11/dark/gpui/settings-model-guide-empty.png) | [Fuju](linux-x11/dark/fuju/settings-model-guide-empty.png) | 23.62% | 2.56 |
| Thread delete | [Original](linux-x11/dark/gpui/thread-delete.png) | [Fuju](linux-x11/dark/fuju/thread-delete.png) | 7.59% | 2.43 |
| Thread export | [Original](linux-x11/dark/gpui/thread-export.png) | [Fuju](linux-x11/dark/fuju/thread-export.png) | 6.84% | 1.24 |
| Thread menu | [Original](linux-x11/dark/gpui/thread-menu.png) | [Fuju](linux-x11/dark/fuju/thread-menu.png) | 6.89% | 3.14 |
| Thread move | [Original](linux-x11/dark/gpui/thread-move.png) | [Fuju](linux-x11/dark/fuju/thread-move.png) | 10.71% | 3.01 |
| Thread move selected | [Original](linux-x11/dark/gpui/thread-move-selected.png) | [Fuju](linux-x11/dark/fuju/thread-move-selected.png) | 10.84% | 3.00 |
| Thread move targets | [Original](linux-x11/dark/gpui/thread-move-targets.png) | [Fuju](linux-x11/dark/fuju/thread-move-targets.png) | 10.21% | 2.86 |
| Thread rename | [Original](linux-x11/dark/gpui/thread-rename.png) | [Fuju](linux-x11/dark/fuju/thread-rename.png) | 5.66% | 2.85 |

## Linux compact window

### Light

#### Mobile navigation

[![Mobile navigation 1, light, original and Fuju](contact-sheets/linux-compact-light-mobile-navigation-1.jpg)](contact-sheets/linux-compact-light-mobile-navigation-1.jpg)

[![Mobile navigation 2, light, original and Fuju](contact-sheets/linux-compact-light-mobile-navigation-2.jpg)](contact-sheets/linux-compact-light-mobile-navigation-2.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Machines | [Original](linux-compact/light/gpui/machines.png) | [Fuju](linux-compact/light/fuju/machines.png) | 2.15% | 0.84 |
| Pair | [Original](linux-compact/light/gpui/pair.png) | [Fuju](linux-compact/light/fuju/pair.png) | 3.94% | 0.88 |
| Saved machine group | [Original](linux-compact/light/gpui/compact-machines-saved-group.png) | [Fuju](linux-compact/light/fuju/compact-machines-saved-group.png) | 23.38% | 4.78 |
| Machine group workspace | [Original](linux-compact/light/gpui/compact-sidebar-machine-group.png) | [Fuju](linux-compact/light/fuju/compact-sidebar-machine-group.png) | 2.67% | 1.93 |
| Grouped threads | [Original](linux-compact/light/gpui/threads.png) | [Fuju](linux-compact/light/fuju/threads.png) | 3.23% | 1.80 |
| Flat threads | [Original](linux-compact/light/gpui/threads-flat.png) | [Fuju](linux-compact/light/fuju/threads-flat.png) | 3.65% | 2.10 |
| Thread | [Original](linux-compact/light/gpui/chat.png) | [Fuju](linux-compact/light/fuju/chat.png) | 7.23% | 1.31 |
| Panel | [Original](linux-compact/light/gpui/panel.png) | [Fuju](linux-compact/light/fuju/panel.png) | 12.76% | 4.18 |
| Pull request detail | [Original](linux-compact/light/gpui/pull-request-detail.png) | [Fuju](linux-compact/light/fuju/pull-request-detail.png) | 5.49% | 2.46 |
| Settings | [Original](linux-compact/light/gpui/settings.png) | [Fuju](linux-compact/light/fuju/settings.png) | 11.65% | 3.27 |
| Thread context menu | [Original](linux-compact/light/gpui/arrange-menu.png) | [Fuju](linux-compact/light/fuju/arrange-menu.png) | 9.40% | 1.16 |
| Arrange threads | [Original](linux-compact/light/gpui/arrange.png) | [Fuju](linux-compact/light/fuju/arrange.png) | 2.05% | 0.60 |

#### Settings

[![Settings 1, light, original and Fuju](contact-sheets/linux-compact-light-settings-1.jpg)](contact-sheets/linux-compact-light-settings-1.jpg)

[![Settings 2, light, original and Fuju](contact-sheets/linux-compact-light-settings-2.jpg)](contact-sheets/linux-compact-light-settings-2.jpg)

[![Settings 3, light, original and Fuju](contact-sheets/linux-compact-light-settings-3.jpg)](contact-sheets/linux-compact-light-settings-3.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| General | [Original](linux-compact/light/gpui/settings-general.png) | [Fuju](linux-compact/light/fuju/settings-general.png) | 4.26% | 1.74 |
| Threads | [Original](linux-compact/light/gpui/settings-threads.png) | [Fuju](linux-compact/light/fuju/settings-threads.png) | 12.81% | 4.31 |
| Control | [Original](linux-compact/light/gpui/settings-control.png) | [Fuju](linux-compact/light/fuju/settings-control.png) | 10.32% | 3.51 |
| Collaboration | [Original](linux-compact/light/gpui/settings-collaboration.png) | [Fuju](linux-compact/light/fuju/settings-collaboration.png) | 13.92% | 3.36 |
| Harnesses | [Original](linux-compact/light/gpui/settings-harnesses.png) | [Fuju](linux-compact/light/fuju/settings-harnesses.png) | 40.53% | 10.73 |
| Git platforms | [Original](linux-compact/light/gpui/settings-git-platforms.png) | [Fuju](linux-compact/light/fuju/settings-git-platforms.png) | 12.14% | 2.86 |
| Usage | [Original](linux-compact/light/gpui/settings-usage.png) | [Fuju](linux-compact/light/fuju/settings-usage.png) | 4.02% | 0.99 |
| Plugins | [Original](linux-compact/light/gpui/settings-plugins.png) | [Fuju](linux-compact/light/fuju/settings-plugins.png) | 6.34% | 1.36 |
| Archived threads | [Original](linux-compact/light/gpui/settings-archived.png) | [Fuju](linux-compact/light/fuju/settings-archived.png) | 1.23% | 0.73 |
| Computer use | [Original](linux-compact/light/gpui/settings-computer-use.png) | [Fuju](linux-compact/light/fuju/settings-computer-use.png) | 14.73% | 3.94 |
| Maintenance | [Original](linux-compact/light/gpui/settings-maintenance.png) | [Fuju](linux-compact/light/fuju/settings-maintenance.png) | 8.99% | 2.60 |
| Project thread rules | [Original](linux-compact/light/gpui/settings-thread-rules.png) | [Fuju](linux-compact/light/fuju/settings-thread-rules.png) | 6.95% | 2.24 |
| Git platform | [Original](linux-compact/light/gpui/settings-source-control-host.png) | [Fuju](linux-compact/light/fuju/settings-source-control-host.png) | 12.89% | 5.16 |
| Harness account | [Original](linux-compact/light/gpui/settings-harness-detail.png) | [Fuju](linux-compact/light/fuju/settings-harness-detail.png) | 6.21% | 2.53 |
| Claude Code plugin settings | [Original](linux-compact/light/gpui/settings-plugins-harness.png) | [Fuju](linux-compact/light/fuju/settings-plugins-harness.png) | 10.31% | 3.40 |

#### Additional states

[![Additional states 1, light, original and Fuju](contact-sheets/linux-compact-light-additional-states-1.jpg)](contact-sheets/linux-compact-light-additional-states-1.jpg)

[![Additional states 2, light, original and Fuju](contact-sheets/linux-compact-light-additional-states-2.jpg)](contact-sheets/linux-compact-light-additional-states-2.jpg)

[![Additional states 3, light, original and Fuju](contact-sheets/linux-compact-light-additional-states-3.jpg)](contact-sheets/linux-compact-light-additional-states-3.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Compact activity agents | [Original](linux-compact/light/gpui/compact-activity-agents.png) | [Fuju](linux-compact/light/fuju/compact-activity-agents.png) | 11.27% | 1.68 |
| Compact activity pull requests | [Original](linux-compact/light/gpui/compact-activity-pull-requests.png) | [Fuju](linux-compact/light/fuju/compact-activity-pull-requests.png) | 9.69% | 1.86 |
| Compact activity shortcuts | [Original](linux-compact/light/gpui/compact-activity-shortcuts.png) | [Fuju](linux-compact/light/fuju/compact-activity-shortcuts.png) | 8.68% | 1.22 |
| Compact machine actions | [Original](linux-compact/light/gpui/compact-machine-actions.png) | [Fuju](linux-compact/light/fuju/compact-machine-actions.png) | 6.17% | 1.18 |
| Compact machine remove | [Original](linux-compact/light/gpui/compact-machine-remove.png) | [Fuju](linux-compact/light/fuju/compact-machine-remove.png) | 12.40% | 1.03 |
| Compact pair invalid | [Original](linux-compact/light/gpui/compact-pair-invalid.png) | [Fuju](linux-compact/light/fuju/compact-pair-invalid.png) | 3.66% | 0.78 |
| Composer branches | [Original](linux-compact/light/gpui/composer-branches.png) | [Fuju](linux-compact/light/fuju/composer-branches.png) | 15.83% | 4.18 |
| Composer context observed | [Original](linux-compact/light/gpui/composer-context-observed.png) | [Fuju](linux-compact/light/fuju/composer-context-observed.png) | 6.77% | 1.17 |
| Composer context window | [Original](linux-compact/light/gpui/composer-context-window.png) | [Fuju](linux-compact/light/fuju/composer-context-window.png) | 7.12% | 1.18 |
| Image viewer | [Original](linux-compact/light/gpui/image-viewer.png) | [Fuju](linux-compact/light/fuju/image-viewer.png) | 3.35% | 0.48 |
| Settings harness acp installed | [Original](linux-compact/light/gpui/settings-harness-acp-installed.png) | [Fuju](linux-compact/light/fuju/settings-harness-acp-installed.png) | 10.05% | 2.95 |
| Settings harness acp remove | [Original](linux-compact/light/gpui/settings-harness-acp-remove.png) | [Fuju](linux-compact/light/fuju/settings-harness-acp-remove.png) | 18.68% | 1.89 |
| Settings harness add account | [Original](linux-compact/light/gpui/settings-harness-add-account.png) | [Fuju](linux-compact/light/fuju/settings-harness-add-account.png) | 3.30% | 1.53 |
| Settings harness permissions | [Original](linux-compact/light/gpui/settings-harness-permissions.png) | [Fuju](linux-compact/light/fuju/settings-harness-permissions.png) | 26.71% | 4.73 |
| Settings harness profile | [Original](linux-compact/light/gpui/settings-harness-profile.png) | [Fuju](linux-compact/light/fuju/settings-harness-profile.png) | 5.19% | 1.90 |

### Dark

#### Mobile navigation

[![Mobile navigation 1, dark, original and Fuju](contact-sheets/linux-compact-dark-mobile-navigation-1.jpg)](contact-sheets/linux-compact-dark-mobile-navigation-1.jpg)

[![Mobile navigation 2, dark, original and Fuju](contact-sheets/linux-compact-dark-mobile-navigation-2.jpg)](contact-sheets/linux-compact-dark-mobile-navigation-2.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Machines | [Original](linux-compact/dark/gpui/machines.png) | [Fuju](linux-compact/dark/fuju/machines.png) | 1.98% | 0.84 |
| Pair | [Original](linux-compact/dark/gpui/pair.png) | [Fuju](linux-compact/dark/fuju/pair.png) | 6.39% | 0.90 |
| Saved machine group | [Original](linux-compact/dark/gpui/compact-machines-saved-group.png) | [Fuju](linux-compact/dark/fuju/compact-machines-saved-group.png) | 20.01% | 4.97 |
| Machine group workspace | [Original](linux-compact/dark/gpui/compact-sidebar-machine-group.png) | [Fuju](linux-compact/dark/fuju/compact-sidebar-machine-group.png) | 2.67% | 1.93 |
| Grouped threads | [Original](linux-compact/dark/gpui/threads.png) | [Fuju](linux-compact/dark/fuju/threads.png) | 3.23% | 1.79 |
| Flat threads | [Original](linux-compact/dark/gpui/threads-flat.png) | [Fuju](linux-compact/dark/fuju/threads-flat.png) | 3.66% | 2.05 |
| Thread | [Original](linux-compact/dark/gpui/chat.png) | [Fuju](linux-compact/dark/fuju/chat.png) | 6.52% | 1.30 |
| Panel | [Original](linux-compact/dark/gpui/panel.png) | [Fuju](linux-compact/dark/fuju/panel.png) | 12.72% | 3.93 |
| Pull request detail | [Original](linux-compact/dark/gpui/pull-request-detail.png) | [Fuju](linux-compact/dark/fuju/pull-request-detail.png) | 7.31% | 2.77 |
| Settings | [Original](linux-compact/dark/gpui/settings.png) | [Fuju](linux-compact/dark/fuju/settings.png) | 10.74% | 3.34 |
| Thread context menu | [Original](linux-compact/dark/gpui/arrange-menu.png) | [Fuju](linux-compact/dark/fuju/arrange-menu.png) | 5.16% | 1.09 |
| Arrange threads | [Original](linux-compact/dark/gpui/arrange.png) | [Fuju](linux-compact/dark/fuju/arrange.png) | 2.01% | 0.61 |

#### Settings

[![Settings 1, dark, original and Fuju](contact-sheets/linux-compact-dark-settings-1.jpg)](contact-sheets/linux-compact-dark-settings-1.jpg)

[![Settings 2, dark, original and Fuju](contact-sheets/linux-compact-dark-settings-2.jpg)](contact-sheets/linux-compact-dark-settings-2.jpg)

[![Settings 3, dark, original and Fuju](contact-sheets/linux-compact-dark-settings-3.jpg)](contact-sheets/linux-compact-dark-settings-3.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| General | [Original](linux-compact/dark/gpui/settings-general.png) | [Fuju](linux-compact/dark/fuju/settings-general.png) | 4.95% | 1.74 |
| Threads | [Original](linux-compact/dark/gpui/settings-threads.png) | [Fuju](linux-compact/dark/fuju/settings-threads.png) | 14.89% | 4.29 |
| Control | [Original](linux-compact/dark/gpui/settings-control.png) | [Fuju](linux-compact/dark/fuju/settings-control.png) | 12.65% | 3.33 |
| Collaboration | [Original](linux-compact/dark/gpui/settings-collaboration.png) | [Fuju](linux-compact/dark/fuju/settings-collaboration.png) | 13.76% | 3.18 |
| Harnesses | [Original](linux-compact/dark/gpui/settings-harnesses.png) | [Fuju](linux-compact/dark/fuju/settings-harnesses.png) | 11.44% | 3.67 |
| Git platforms | [Original](linux-compact/dark/gpui/settings-git-platforms.png) | [Fuju](linux-compact/dark/fuju/settings-git-platforms.png) | 12.10% | 2.74 |
| Usage | [Original](linux-compact/dark/gpui/settings-usage.png) | [Fuju](linux-compact/dark/fuju/settings-usage.png) | 5.71% | 1.01 |
| Plugins | [Original](linux-compact/dark/gpui/settings-plugins.png) | [Fuju](linux-compact/dark/fuju/settings-plugins.png) | 5.45% | 1.21 |
| Archived threads | [Original](linux-compact/dark/gpui/settings-archived.png) | [Fuju](linux-compact/dark/fuju/settings-archived.png) | 1.24% | 0.75 |
| Computer use | [Original](linux-compact/dark/gpui/settings-computer-use.png) | [Fuju](linux-compact/dark/fuju/settings-computer-use.png) | 15.47% | 3.92 |
| Maintenance | [Original](linux-compact/dark/gpui/settings-maintenance.png) | [Fuju](linux-compact/dark/fuju/settings-maintenance.png) | 8.83% | 2.52 |
| Project thread rules | [Original](linux-compact/dark/gpui/settings-thread-rules.png) | [Fuju](linux-compact/dark/fuju/settings-thread-rules.png) | 6.84% | 2.68 |
| Git platform | [Original](linux-compact/dark/gpui/settings-source-control-host.png) | [Fuju](linux-compact/dark/fuju/settings-source-control-host.png) | 15.53% | 4.72 |
| Harness account | [Original](linux-compact/dark/gpui/settings-harness-detail.png) | [Fuju](linux-compact/dark/fuju/settings-harness-detail.png) | 6.39% | 2.62 |
| Claude Code plugin settings | [Original](linux-compact/dark/gpui/settings-plugins-harness.png) | [Fuju](linux-compact/dark/fuju/settings-plugins-harness.png) | 10.13% | 3.11 |

#### Additional states

[![Additional states 1, dark, original and Fuju](contact-sheets/linux-compact-dark-additional-states-1.jpg)](contact-sheets/linux-compact-dark-additional-states-1.jpg)

[![Additional states 2, dark, original and Fuju](contact-sheets/linux-compact-dark-additional-states-2.jpg)](contact-sheets/linux-compact-dark-additional-states-2.jpg)

[![Additional states 3, dark, original and Fuju](contact-sheets/linux-compact-dark-additional-states-3.jpg)](contact-sheets/linux-compact-dark-additional-states-3.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Compact activity agents | [Original](linux-compact/dark/gpui/compact-activity-agents.png) | [Fuju](linux-compact/dark/fuju/compact-activity-agents.png) | 9.25% | 1.48 |
| Compact activity pull requests | [Original](linux-compact/dark/gpui/compact-activity-pull-requests.png) | [Fuju](linux-compact/dark/fuju/compact-activity-pull-requests.png) | 7.85% | 1.62 |
| Compact activity shortcuts | [Original](linux-compact/dark/gpui/compact-activity-shortcuts.png) | [Fuju](linux-compact/dark/fuju/compact-activity-shortcuts.png) | 7.62% | 1.13 |
| Compact machine actions | [Original](linux-compact/dark/gpui/compact-machine-actions.png) | [Fuju](linux-compact/dark/fuju/compact-machine-actions.png) | 3.40% | 1.15 |
| Compact machine remove | [Original](linux-compact/dark/gpui/compact-machine-remove.png) | [Fuju](linux-compact/dark/fuju/compact-machine-remove.png) | 9.21% | 0.69 |
| Compact pair invalid | [Original](linux-compact/dark/gpui/compact-pair-invalid.png) | [Fuju](linux-compact/dark/fuju/compact-pair-invalid.png) | 6.17% | 0.89 |
| Composer branches | [Original](linux-compact/dark/gpui/composer-branches.png) | [Fuju](linux-compact/dark/fuju/composer-branches.png) | 12.97% | 4.12 |
| Composer context edit | [Original](linux-compact/dark/gpui/composer-context-edit.png) | [Fuju](linux-compact/dark/fuju/composer-context-edit.png) | 7.63% | 3.06 |
| Composer context invalid | [Original](linux-compact/dark/gpui/composer-context-invalid.png) | [Fuju](linux-compact/dark/fuju/composer-context-invalid.png) | 15.33% | 3.66 |
| Composer context observed | [Original](linux-compact/dark/gpui/composer-context-observed.png) | [Fuju](linux-compact/dark/fuju/composer-context-observed.png) | 5.36% | 0.93 |
| Composer context window | [Original](linux-compact/dark/gpui/composer-context-window.png) | [Fuju](linux-compact/dark/fuju/composer-context-window.png) | 5.29% | 0.95 |
| Image viewer | [Original](linux-compact/dark/gpui/image-viewer.png) | [Fuju](linux-compact/dark/fuju/image-viewer.png) | 2.13% | 0.43 |
| Settings harness add account | [Original](linux-compact/dark/gpui/settings-harness-add-account.png) | [Fuju](linux-compact/dark/fuju/settings-harness-add-account.png) | 3.37% | 1.55 |
| Settings harness permissions | [Original](linux-compact/dark/gpui/settings-harness-permissions.png) | [Fuju](linux-compact/dark/fuju/settings-harness-permissions.png) | 19.68% | 3.87 |
| Settings harness profile | [Original](linux-compact/dark/gpui/settings-harness-profile.png) | [Fuju](linux-compact/dark/fuju/settings-harness-profile.png) | 5.30% | 1.93 |

## Mobile web

### Light

#### Browser routes

[![Browser routes 1, light, original and Fuju](contact-sheets/mobile-web-light-browser-routes-1.jpg)](contact-sheets/mobile-web-light-browser-routes-1.jpg)

[![Browser routes 2, light, original and Fuju](contact-sheets/mobile-web-light-browser-routes-2.jpg)](contact-sheets/mobile-web-light-browser-routes-2.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Sign in to the host | [Original](mobile-web/light/gpui/browser-sign-in.png) | [Fuju](mobile-web/light/fuju/browser-sign-in.png) | 0.00% | 0.00 |
| Workspace | [Original](mobile-web/light/gpui/web-narrow-workspace.png) | [Fuju](mobile-web/light/fuju/web-narrow-workspace.png) | 7.47% | 2.45 |
| Thread | [Original](mobile-web/light/gpui/web-narrow-thread.png) | [Fuju](mobile-web/light/fuju/web-narrow-thread.png) | 16.58% | 1.82 |
| Settings | [Original](mobile-web/light/gpui/web-narrow-settings.png) | [Fuju](mobile-web/light/fuju/web-narrow-settings.png) | 8.89% | 1.65 |
| Command palette | [Original](mobile-web/light/gpui/web-narrow-palette.png) | [Fuju](mobile-web/light/fuju/web-narrow-palette.png) | 23.94% | 1.09 |
| Changes | [Original](mobile-web/light/gpui/web-narrow-diff.png) | [Fuju](mobile-web/light/fuju/web-narrow-diff.png) | 9.53% | 2.28 |
| Plan | [Original](mobile-web/light/gpui/web-narrow-plan.png) | [Fuju](mobile-web/light/fuju/web-narrow-plan.png) | 1.69% | 0.90 |
| Pull requests | [Original](mobile-web/light/gpui/web-narrow-pull-requests.png) | [Fuju](mobile-web/light/fuju/web-narrow-pull-requests.png) | 4.37% | 2.55 |
| Terminal | [Original](mobile-web/light/gpui/web-narrow-terminal.png) | [Fuju](mobile-web/light/fuju/web-narrow-terminal.png) | 11.04% | 1.78 |

#### Additional states

[![Additional states 1, light, original and Fuju](contact-sheets/mobile-web-light-additional-states-1.jpg)](contact-sheets/mobile-web-light-additional-states-1.jpg)

[![Additional states 2, light, original and Fuju](contact-sheets/mobile-web-light-additional-states-2.jpg)](contact-sheets/mobile-web-light-additional-states-2.jpg)

[![Additional states 3, light, original and Fuju](contact-sheets/mobile-web-light-additional-states-3.jpg)](contact-sheets/mobile-web-light-additional-states-3.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Browser login | [Original](mobile-web/light/gpui/browser-login.png) | [Fuju](mobile-web/light/fuju/browser-login.png) | 0.00% | 0.00 |
| Settings archived | [Original](mobile-web/light/gpui/settings-archived.png) | [Fuju](mobile-web/light/fuju/settings-archived.png) | 38.61% | 2.28 |
| Settings collaboration | [Original](mobile-web/light/gpui/settings-collaboration.png) | [Fuju](mobile-web/light/fuju/settings-collaboration.png) | 30.56% | 2.34 |
| Settings computer use | [Original](mobile-web/light/gpui/settings-computer-use.png) | [Fuju](mobile-web/light/fuju/settings-computer-use.png) | 20.93% | 2.12 |
| Settings control | [Original](mobile-web/light/gpui/settings-control.png) | [Fuju](mobile-web/light/fuju/settings-control.png) | 19.54% | 2.02 |
| Settings git platforms | [Original](mobile-web/light/gpui/settings-git-platforms.png) | [Fuju](mobile-web/light/fuju/settings-git-platforms.png) | 33.80% | 2.26 |
| Settings harness install | [Original](mobile-web/light/gpui/settings-harness-install.png) | [Fuju](mobile-web/light/fuju/settings-harness-install.png) | 40.03% | 11.04 |
| Settings harnesses | [Original](mobile-web/light/gpui/settings-harnesses.png) | [Fuju](mobile-web/light/fuju/settings-harnesses.png) | 27.71% | 5.56 |
| Settings maintenance | [Original](mobile-web/light/gpui/settings-maintenance.png) | [Fuju](mobile-web/light/fuju/settings-maintenance.png) | 33.49% | 5.47 |
| Settings plugins | [Original](mobile-web/light/gpui/settings-plugins.png) | [Fuju](mobile-web/light/fuju/settings-plugins.png) | 38.32% | 6.28 |
| Settings remote | [Original](mobile-web/light/gpui/settings-remote.png) | [Fuju](mobile-web/light/fuju/settings-remote.png) | 23.26% | 5.77 |
| Settings threads | [Original](mobile-web/light/gpui/settings-threads.png) | [Fuju](mobile-web/light/fuju/settings-threads.png) | 19.75% | 1.64 |
| Settings usage | [Original](mobile-web/light/gpui/settings-usage.png) | [Fuju](mobile-web/light/fuju/settings-usage.png) | 24.49% | 3.84 |
| Web review files | [Original](mobile-web/light/gpui/web-review-files.png) | [Fuju](mobile-web/light/fuju/web-review-files.png) | 15.14% | 4.92 |

### Dark

#### Browser routes

[![Browser routes 1, dark, original and Fuju](contact-sheets/mobile-web-dark-browser-routes-1.jpg)](contact-sheets/mobile-web-dark-browser-routes-1.jpg)

[![Browser routes 2, dark, original and Fuju](contact-sheets/mobile-web-dark-browser-routes-2.jpg)](contact-sheets/mobile-web-dark-browser-routes-2.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Sign in to the host | [Original](mobile-web/dark/gpui/browser-sign-in.png) | [Fuju](mobile-web/dark/fuju/browser-sign-in.png) | 0.00% | 0.00 |
| Workspace | [Original](mobile-web/dark/gpui/web-narrow-workspace.png) | [Fuju](mobile-web/dark/fuju/web-narrow-workspace.png) | 6.14% | 2.61 |
| Thread | [Original](mobile-web/dark/gpui/web-narrow-thread.png) | [Fuju](mobile-web/dark/fuju/web-narrow-thread.png) | 12.75% | 1.35 |
| Settings | [Original](mobile-web/dark/gpui/web-narrow-settings.png) | [Fuju](mobile-web/dark/fuju/web-narrow-settings.png) | 6.35% | 1.76 |
| Command palette | [Original](mobile-web/dark/gpui/web-narrow-palette.png) | [Fuju](mobile-web/dark/fuju/web-narrow-palette.png) | 10.99% | 3.42 |
| Changes | [Original](mobile-web/dark/gpui/web-narrow-diff.png) | [Fuju](mobile-web/dark/fuju/web-narrow-diff.png) | 9.54% | 1.92 |
| Plan | [Original](mobile-web/dark/gpui/web-narrow-plan.png) | [Fuju](mobile-web/dark/fuju/web-narrow-plan.png) | 1.70% | 0.76 |
| Pull requests | [Original](mobile-web/dark/gpui/web-narrow-pull-requests.png) | [Fuju](mobile-web/dark/fuju/web-narrow-pull-requests.png) | 4.39% | 2.21 |
| Terminal | [Original](mobile-web/dark/gpui/web-narrow-terminal.png) | [Fuju](mobile-web/dark/fuju/web-narrow-terminal.png) | 10.35% | 2.38 |

#### Additional states

[![Additional states 1, dark, original and Fuju](contact-sheets/mobile-web-dark-additional-states-1.jpg)](contact-sheets/mobile-web-dark-additional-states-1.jpg)

[![Additional states 2, dark, original and Fuju](contact-sheets/mobile-web-dark-additional-states-2.jpg)](contact-sheets/mobile-web-dark-additional-states-2.jpg)

[![Additional states 3, dark, original and Fuju](contact-sheets/mobile-web-dark-additional-states-3.jpg)](contact-sheets/mobile-web-dark-additional-states-3.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Browser login | [Original](mobile-web/dark/gpui/browser-login.png) | [Fuju](mobile-web/dark/fuju/browser-login.png) | 0.00% | 0.00 |
| Settings archived | [Original](mobile-web/dark/gpui/settings-archived.png) | [Fuju](mobile-web/dark/fuju/settings-archived.png) | 37.87% | 1.93 |
| Settings collaboration | [Original](mobile-web/dark/gpui/settings-collaboration.png) | [Fuju](mobile-web/dark/fuju/settings-collaboration.png) | 29.79% | 2.04 |
| Settings computer use | [Original](mobile-web/dark/gpui/settings-computer-use.png) | [Fuju](mobile-web/dark/fuju/settings-computer-use.png) | 20.18% | 1.99 |
| Settings control | [Original](mobile-web/dark/gpui/settings-control.png) | [Fuju](mobile-web/dark/fuju/settings-control.png) | 18.79% | 1.88 |
| Settings git platforms | [Original](mobile-web/dark/gpui/settings-git-platforms.png) | [Fuju](mobile-web/dark/fuju/settings-git-platforms.png) | 33.04% | 1.89 |
| Settings harness install | [Original](mobile-web/dark/gpui/settings-harness-install.png) | [Fuju](mobile-web/dark/fuju/settings-harness-install.png) | 34.74% | 6.20 |
| Settings harnesses | [Original](mobile-web/dark/gpui/settings-harnesses.png) | [Fuju](mobile-web/dark/fuju/settings-harnesses.png) | 26.79% | 4.65 |
| Settings maintenance | [Original](mobile-web/dark/gpui/settings-maintenance.png) | [Fuju](mobile-web/dark/fuju/settings-maintenance.png) | 32.40% | 4.83 |
| Settings plugins | [Original](mobile-web/dark/gpui/settings-plugins.png) | [Fuju](mobile-web/dark/fuju/settings-plugins.png) | 37.56% | 4.93 |
| Settings remote | [Original](mobile-web/dark/gpui/settings-remote.png) | [Fuju](mobile-web/dark/fuju/settings-remote.png) | 22.98% | 6.57 |
| Settings threads | [Original](mobile-web/dark/gpui/settings-threads.png) | [Fuju](mobile-web/dark/fuju/settings-threads.png) | 19.00% | 1.52 |
| Settings usage | [Original](mobile-web/dark/gpui/settings-usage.png) | [Fuju](mobile-web/dark/fuju/settings-usage.png) | 23.68% | 3.33 |

## Desktop web

### Light

#### Browser routes

[![Browser routes 1, light, original and Fuju](contact-sheets/desktop-web-light-browser-routes-1.jpg)](contact-sheets/desktop-web-light-browser-routes-1.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Sign in to the host | [Original](desktop-web/light/gpui/browser-sign-in.png) | [Fuju](desktop-web/light/fuju/browser-sign-in.png) | 0.00% | 0.00 |

#### Additional states

[![Additional states 1, light, original and Fuju](contact-sheets/desktop-web-light-additional-states-1.jpg)](contact-sheets/desktop-web-light-additional-states-1.jpg)

[![Additional states 2, light, original and Fuju](contact-sheets/desktop-web-light-additional-states-2.jpg)](contact-sheets/desktop-web-light-additional-states-2.jpg)

[![Additional states 3, light, original and Fuju](contact-sheets/desktop-web-light-additional-states-3.jpg)](contact-sheets/desktop-web-light-additional-states-3.jpg)

[![Additional states 4, light, original and Fuju](contact-sheets/desktop-web-light-additional-states-4.jpg)](contact-sheets/desktop-web-light-additional-states-4.jpg)

[![Additional states 5, light, original and Fuju](contact-sheets/desktop-web-light-additional-states-5.jpg)](contact-sheets/desktop-web-light-additional-states-5.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Settings acp custom | [Original](desktop-web/light/gpui/settings-acp-custom.png) | [Fuju](desktop-web/light/fuju/settings-acp-custom.png) | 49.59% | 3.44 |
| Settings acp marketplace | [Original](desktop-web/light/gpui/settings-acp-marketplace.png) | [Fuju](desktop-web/light/fuju/settings-acp-marketplace.png) | 46.74% | 2.43 |
| Settings add git platform | [Original](desktop-web/light/gpui/settings-add-git-platform.png) | [Fuju](desktop-web/light/fuju/settings-add-git-platform.png) | 60.74% | 3.85 |
| Settings archived | [Original](desktop-web/light/gpui/settings-archived.png) | [Fuju](desktop-web/light/fuju/settings-archived.png) | 80.05% | 2.48 |
| Settings collaboration | [Original](desktop-web/light/gpui/settings-collaboration.png) | [Fuju](desktop-web/light/fuju/settings-collaboration.png) | 69.53% | 4.79 |
| Settings computer use | [Original](desktop-web/light/gpui/settings-computer-use.png) | [Fuju](desktop-web/light/fuju/settings-computer-use.png) | 59.10% | 3.28 |
| Settings control | [Original](desktop-web/light/gpui/settings-control.png) | [Fuju](desktop-web/light/fuju/settings-control.png) | 29.28% | 2.90 |
| Settings edit collaboration | [Original](desktop-web/light/gpui/settings-edit-collaboration.png) | [Fuju](desktop-web/light/fuju/settings-edit-collaboration.png) | 45.48% | 4.83 |
| Settings general | [Original](desktop-web/light/gpui/settings-general.png) | [Fuju](desktop-web/light/fuju/settings-general.png) | 64.13% | 2.69 |
| Settings git host | [Original](desktop-web/light/gpui/settings-git-host.png) | [Fuju](desktop-web/light/fuju/settings-git-host.png) | 60.20% | 3.46 |
| Settings git platforms | [Original](desktop-web/light/gpui/settings-git-platforms.png) | [Fuju](desktop-web/light/fuju/settings-git-platforms.png) | 60.06% | 3.65 |
| Settings harness account | [Original](desktop-web/light/gpui/settings-harness-account.png) | [Fuju](desktop-web/light/fuju/settings-harness-account.png) | 42.86% | 4.97 |
| Settings harness install | [Original](desktop-web/light/gpui/settings-harness-install.png) | [Fuju](desktop-web/light/fuju/settings-harness-install.png) | 60.70% | 4.33 |
| Settings harnesses | [Original](desktop-web/light/gpui/settings-harnesses.png) | [Fuju](desktop-web/light/fuju/settings-harnesses.png) | 56.12% | 3.56 |
| Settings host managed | [Original](desktop-web/light/gpui/settings-host-managed.png) | [Fuju](desktop-web/light/fuju/settings-host-managed.png) | 56.49% | 4.57 |
| Settings model guide | [Original](desktop-web/light/gpui/settings-model-guide.png) | [Fuju](desktop-web/light/fuju/settings-model-guide.png) | 62.37% | 5.29 |
| Settings new collaboration | [Original](desktop-web/light/gpui/settings-new-collaboration.png) | [Fuju](desktop-web/light/fuju/settings-new-collaboration.png) | 48.29% | 5.73 |
| Settings plugins | [Original](desktop-web/light/gpui/settings-plugins.png) | [Fuju](desktop-web/light/fuju/settings-plugins.png) | 64.77% | 4.54 |
| Settings project thread rules | [Original](desktop-web/light/gpui/settings-project-thread-rules.png) | [Fuju](desktop-web/light/fuju/settings-project-thread-rules.png) | 46.00% | 5.26 |
| Settings remote | [Original](desktop-web/light/gpui/settings-remote.png) | [Fuju](desktop-web/light/fuju/settings-remote.png) | 61.00% | 5.76 |
| Settings threads | [Original](desktop-web/light/gpui/settings-threads.png) | [Fuju](desktop-web/light/fuju/settings-threads.png) | 33.55% | 4.69 |
| Settings usage | [Original](desktop-web/light/gpui/settings-usage.png) | [Fuju](desktop-web/light/fuju/settings-usage.png) | 58.70% | 3.21 |
| Web review approve | [Original](desktop-web/light/gpui/web-review-approve.png) | [Fuju](desktop-web/light/fuju/web-review-approve.png) | 61.23% | 8.61 |
| Web review conversation | [Original](desktop-web/light/gpui/web-review-conversation.png) | [Fuju](desktop-web/light/fuju/web-review-conversation.png) | 12.13% | 4.53 |
| Web review files | [Original](desktop-web/light/gpui/web-review-files.png) | [Fuju](desktop-web/light/fuju/web-review-files.png) | 12.90% | 4.03 |
| Web review labels | [Original](desktop-web/light/gpui/web-review-labels.png) | [Fuju](desktop-web/light/fuju/web-review-labels.png) | 40.42% | 6.76 |
| Web review reviewers | [Original](desktop-web/light/gpui/web-review-reviewers.png) | [Fuju](desktop-web/light/fuju/web-review-reviewers.png) | 42.47% | 6.18 |
| Web review summary | [Original](desktop-web/light/gpui/web-review-summary.png) | [Fuju](desktop-web/light/fuju/web-review-summary.png) | 61.22% | 8.10 |

### Dark

#### Browser routes

[![Browser routes 1, dark, original and Fuju](contact-sheets/desktop-web-dark-browser-routes-1.jpg)](contact-sheets/desktop-web-dark-browser-routes-1.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Sign in to the host | [Original](desktop-web/dark/gpui/browser-sign-in.png) | [Fuju](desktop-web/dark/fuju/browser-sign-in.png) | 0.00% | 0.00 |

#### Additional states

[![Additional states 1, dark, original and Fuju](contact-sheets/desktop-web-dark-additional-states-1.jpg)](contact-sheets/desktop-web-dark-additional-states-1.jpg)

[![Additional states 2, dark, original and Fuju](contact-sheets/desktop-web-dark-additional-states-2.jpg)](contact-sheets/desktop-web-dark-additional-states-2.jpg)

[![Additional states 3, dark, original and Fuju](contact-sheets/desktop-web-dark-additional-states-3.jpg)](contact-sheets/desktop-web-dark-additional-states-3.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Settings browse plugins codex | [Original](desktop-web/dark/gpui/settings-browse-plugins-codex.png) | [Fuju](desktop-web/dark/fuju/settings-browse-plugins-codex.png) | 76.94% | 2.57 |
| Settings browse plugins grok | [Original](desktop-web/dark/gpui/settings-browse-plugins-grok.png) | [Fuju](desktop-web/dark/fuju/settings-browse-plugins-grok.png) | 76.94% | 2.55 |
| Settings device revoke | [Original](desktop-web/dark/gpui/settings-device-revoke.png) | [Fuju](desktop-web/dark/fuju/settings-device-revoke.png) | 57.04% | 2.50 |
| Settings group device revoke | [Original](desktop-web/dark/gpui/settings-group-device-revoke.png) | [Fuju](desktop-web/dark/fuju/settings-group-device-revoke.png) | 55.50% | 3.66 |
| Settings plugins antigravity | [Original](desktop-web/dark/gpui/settings-plugins-antigravity.png) | [Fuju](desktop-web/dark/fuju/settings-plugins-antigravity.png) | 70.76% | 2.58 |
| Settings plugins codex | [Original](desktop-web/dark/gpui/settings-plugins-codex.png) | [Fuju](desktop-web/dark/fuju/settings-plugins-codex.png) | 67.60% | 2.80 |
| Settings plugins grok | [Original](desktop-web/dark/gpui/settings-plugins-grok.png) | [Fuju](desktop-web/dark/fuju/settings-plugins-grok.png) | 67.59% | 2.91 |
| Settings plugins opencode | [Original](desktop-web/dark/gpui/settings-plugins-opencode.png) | [Fuju](desktop-web/dark/fuju/settings-plugins-opencode.png) | 70.75% | 2.74 |
| Settings plugins pi | [Original](desktop-web/dark/gpui/settings-plugins-pi.png) | [Fuju](desktop-web/dark/fuju/settings-plugins-pi.png) | 67.62% | 2.94 |
| Web review approve | [Original](desktop-web/dark/gpui/web-review-approve.png) | [Fuju](desktop-web/dark/fuju/web-review-approve.png) | 56.66% | 8.77 |
| Web review conversation | [Original](desktop-web/dark/gpui/web-review-conversation.png) | [Fuju](desktop-web/dark/fuju/web-review-conversation.png) | 11.01% | 4.77 |
| Web review files | [Original](desktop-web/dark/gpui/web-review-files.png) | [Fuju](desktop-web/dark/fuju/web-review-files.png) | 11.71% | 4.40 |
| Web review labels | [Original](desktop-web/dark/gpui/web-review-labels.png) | [Fuju](desktop-web/dark/fuju/web-review-labels.png) | 36.55% | 7.09 |
| Web review reviewers | [Original](desktop-web/dark/gpui/web-review-reviewers.png) | [Fuju](desktop-web/dark/fuju/web-review-reviewers.png) | 37.10% | 6.98 |
| Web review summary | [Original](desktop-web/dark/gpui/web-review-summary.png) | [Fuju](desktop-web/dark/fuju/web-review-summary.png) | 56.64% | 8.74 |

## Linux Wayland desktop

### Light

#### Tools

[![Tools 1, light, original and Fuju](contact-sheets/linux-wayland-light-tools-1.jpg)](contact-sheets/linux-wayland-light-tools-1.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Preview | [Original](linux-wayland/light/gpui/preview.png) | [Fuju](linux-wayland/light/fuju/preview.png) | 9.79% | 3.27 |

### Dark

#### Tools

[![Tools 1, dark, original and Fuju](contact-sheets/linux-wayland-dark-tools-1.jpg)](contact-sheets/linux-wayland-dark-tools-1.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Preview | [Original](linux-wayland/dark/gpui/preview.png) | [Fuju](linux-wayland/dark/fuju/preview.png) | 6.76% | 3.66 |

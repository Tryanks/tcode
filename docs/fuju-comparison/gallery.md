# Screenshot gallery

170 state/theme pairs have both full-size frames. 20 entries in the inventory lack one or both frames. Changed pixels and mean absolute per-channel error compare the original and Fuju PNGs at their captured size.

0 pairs have identical RGB pixels. Across the captured pairs, the fraction of pixel locations that differ ranges from 2.78% to 100.00%.

[Linux desktop](#linux-desktop) · [Linux compact window](#linux-compact-window) · [Mobile web](#mobile-web)

| Surface | Theme | Paired states | Awaiting one or both images |
| --- | --- | ---: | ---: |
| Linux desktop | light | 68 | 3 |
| Linux desktop | dark | 69 | 2 |
| Linux compact window | light | 11 | 4 |
| Linux compact window | dark | 12 | 3 |
| Mobile web | light | 8 | 1 |
| Mobile web | dark | 2 | 7 |

### Largest measured differences

| Surface, theme and state | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Mobile web, light, browser-sign-in | [Original](mobile-web/light/gpui/browser-sign-in.png) | [Fuju](mobile-web/light/fuju/browser-sign-in.png) | 92.15% | 23.91 |
| Mobile web, dark, browser-sign-in | [Original](mobile-web/dark/gpui/browser-sign-in.png) | [Fuju](mobile-web/dark/fuju/browser-sign-in.png) | 100.00% | 23.75 |
| Linux compact window, dark, settings-harness-detail | [Original](linux-compact/dark/gpui/settings-harness-detail.png) | [Fuju](linux-compact/dark/fuju/settings-harness-detail.png) | 67.12% | 12.16 |
| Linux compact window, light, chat | [Original](linux-compact/light/gpui/chat.png) | [Fuju](linux-compact/light/fuju/chat.png) | 100.00% | 11.12 |
| Linux compact window, dark, chat | [Original](linux-compact/dark/gpui/chat.png) | [Fuju](linux-compact/dark/fuju/chat.png) | 99.72% | 10.77 |

## Linux desktop

### Light

#### Workspace

[![Workspace 1, light, original and Fuju](contact-sheets/linux-x11-light-workspace-1.jpg)](contact-sheets/linux-x11-light-workspace-1.jpg)

[![Workspace 2, light, original and Fuju](contact-sheets/linux-x11-light-workspace-2.jpg)](contact-sheets/linux-x11-light-workspace-2.jpg)

[![Workspace 3, light, original and Fuju](contact-sheets/linux-x11-light-workspace-3.jpg)](contact-sheets/linux-x11-light-workspace-3.jpg)

[![Workspace 4, light, original and Fuju](contact-sheets/linux-x11-light-workspace-4.jpg)](contact-sheets/linux-x11-light-workspace-4.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Populated conversation | [Original](linux-x11/light/gpui/chat.png) | [Fuju](linux-x11/light/fuju/chat.png) | 18.45% | 3.60 |
| Conversation with linked work | [Original](linux-x11/light/gpui/chat-linked.png) | [Fuju](linux-x11/light/fuju/chat-linked.png) | 19.54% | 4.40 |
| Eight activity cards (1500 × 1000) | [Original](linux-x11/light/gpui/workspace-activity.png) | [Fuju](linux-x11/light/fuju/workspace-activity.png) | 27.17% | 6.76 |
| Existing empty thread | [Original](linux-x11/light/gpui/empty.png) | [Fuju](linux-x11/light/fuju/empty.png) | 16.41% | 2.10 |
| Welcome | [Original](linux-x11/light/gpui/empty-no-project.png) | [Fuju](linux-x11/light/fuju/empty-no-project.png) | 18.21% | 2.60 |
| New thread | [Original](linux-x11/light/gpui/draft.png) | [Fuju](linux-x11/light/fuju/draft.png) | 20.05% | 4.15 |
| Question | [Original](linux-x11/light/gpui/question.png) | [Fuju](linux-x11/light/fuju/question.png) | 34.49% | 5.58 |
| Expanded work log | Missing | Missing | — | — |
| Queued messages | [Original](linux-x11/light/gpui/queue.png) | [Fuju](linux-x11/light/fuju/queue.png) | 19.75% | 4.56 |
| Work log | [Original](linux-x11/light/gpui/worklog.png) | [Fuju](linux-x11/light/fuju/worklog.png) | 28.61% | 6.08 |
| Approval | [Original](linux-x11/light/gpui/approval.png) | [Fuju](linux-x11/light/fuju/approval.png) | 31.44% | 6.24 |
| Markdown | [Original](linux-x11/light/gpui/markdown.png) | [Fuju](linux-x11/light/fuju/markdown.png) | 22.96% | 5.48 |
| Command palette | [Original](linux-x11/light/gpui/palette.png) | [Fuju](linux-x11/light/fuju/palette.png) | 30.64% | 2.80 |
| Grouped sidebar | [Original](linux-x11/light/gpui/sidebar-grouped.png) | [Fuju](linux-x11/light/fuju/sidebar-grouped.png) | 18.45% | 3.60 |
| Flat sidebar | [Original](linux-x11/light/gpui/sidebar-flat.png) | [Fuju](linux-x11/light/fuju/sidebar-flat.png) | 12.41% | 3.53 |
| Collapsed sidebar | [Original](linux-x11/light/gpui/sidebar-collapsed.png) | [Fuju](linux-x11/light/fuju/sidebar-collapsed.png) | 10.74% | 2.61 |
| Settled threads folded | [Original](linux-x11/light/gpui/sidebar-settled-folded.png) | [Fuju](linux-x11/light/fuju/sidebar-settled-folded.png) | 12.08% | 3.24 |
| Project folded | [Original](linux-x11/light/gpui/sidebar-project-folded.png) | [Fuju](linux-x11/light/fuju/sidebar-project-folded.png) | 11.61% | 3.04 |
| Split right | [Original](linux-x11/light/gpui/panes-columns.png) | [Fuju](linux-x11/light/fuju/panes-columns.png) | 18.29% | 3.99 |
| Split down | [Original](linux-x11/light/gpui/panes-rows.png) | [Fuju](linux-x11/light/fuju/panes-rows.png) | 27.08% | 4.53 |
| Model menu | [Original](linux-x11/light/gpui/composer-models.png) | [Fuju](linux-x11/light/fuju/composer-models.png) | 19.83% | 3.31 |
| Permission menu | [Original](linux-x11/light/gpui/composer-permissions.png) | [Fuju](linux-x11/light/fuju/composer-permissions.png) | 21.39% | 5.00 |
| Project menu | [Original](linux-x11/light/gpui/project-menu.png) | [Fuju](linux-x11/light/fuju/project-menu.png) | 21.55% | 9.96 |

#### Machines

[![Machines 1, light, original and Fuju](contact-sheets/linux-x11-light-machines-1.jpg)](contact-sheets/linux-x11-light-machines-1.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Machines | [Original](linux-x11/light/gpui/machines.png) | [Fuju](linux-x11/light/fuju/machines.png) | 13.18% | 2.15 |
| Pairing form | [Original](linux-x11/light/gpui/pair.png) | [Fuju](linux-x11/light/fuju/pair.png) | 11.33% | 2.22 |
| Saved two-machine group | [Original](linux-x11/light/gpui/machines-saved-group.png) | [Fuju](linux-x11/light/fuju/machines-saved-group.png) | 22.34% | 3.30 |
| Group workspace | [Original](linux-x11/light/gpui/sidebar-machine-group.png) | [Fuju](linux-x11/light/fuju/sidebar-machine-group.png) | 7.59% | 0.49 |

#### Tools

[![Tools 1, light, original and Fuju](contact-sheets/linux-x11-light-tools-1.jpg)](contact-sheets/linux-x11-light-tools-1.jpg)

[![Tools 2, light, original and Fuju](contact-sheets/linux-x11-light-tools-2.jpg)](contact-sheets/linux-x11-light-tools-2.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Changes | [Original](linux-x11/light/gpui/diff.png) | [Fuju](linux-x11/light/fuju/diff.png) | 58.08% | 4.27 |
| Expanded changes | [Original](linux-x11/light/gpui/diff-expanded.png) | [Fuju](linux-x11/light/fuju/diff-expanded.png) | 80.13% | 4.16 |
| Commit dialog | [Original](linux-x11/light/gpui/git-commit.png) | [Fuju](linux-x11/light/fuju/git-commit.png) | 31.45% | 5.01 |
| Plan | [Original](linux-x11/light/gpui/plan.png) | [Fuju](linux-x11/light/fuju/plan.png) | 54.96% | 3.62 |
| Plan with linked work | [Original](linux-x11/light/gpui/plan-linked.png) | [Fuju](linux-x11/light/fuju/plan-linked.png) | 57.66% | 4.47 |
| Changes with linked work | [Original](linux-x11/light/gpui/diff-linked.png) | [Fuju](linux-x11/light/fuju/diff-linked.png) | 60.08% | 5.10 |
| Terminal | [Original](linux-x11/light/gpui/terminal.png) | [Fuju](linux-x11/light/fuju/terminal.png) | 58.28% | 4.54 |
| Subagents | [Original](linux-x11/light/gpui/agents.png) | [Fuju](linux-x11/light/fuju/agents.png) | 57.16% | 4.86 |
| Pull requests | [Original](linux-x11/light/gpui/pull-requests.png) | [Fuju](linux-x11/light/fuju/pull-requests.png) | 54.95% | 4.21 |
| Linked pull requests | [Original](linux-x11/light/gpui/pull-requests-linked.png) | [Fuju](linux-x11/light/fuju/pull-requests-linked.png) | 57.44% | 4.65 |
| Pull request detail | [Original](linux-x11/light/gpui/pull-request-detail.png) | [Fuju](linux-x11/light/fuju/pull-request-detail.png) | 56.97% | 5.92 |
| Preview | [Original](linux-x11/light/gpui/preview.png) | [Fuju](linux-x11/light/fuju/preview.png) | 13.92% | 4.79 |

#### Settings

[![Settings 1, light, original and Fuju](contact-sheets/linux-x11-light-settings-1.jpg)](contact-sheets/linux-x11-light-settings-1.jpg)

[![Settings 2, light, original and Fuju](contact-sheets/linux-x11-light-settings-2.jpg)](contact-sheets/linux-x11-light-settings-2.jpg)

[![Settings 3, light, original and Fuju](contact-sheets/linux-x11-light-settings-3.jpg)](contact-sheets/linux-x11-light-settings-3.jpg)

[![Settings 4, light, original and Fuju](contact-sheets/linux-x11-light-settings-4.jpg)](contact-sheets/linux-x11-light-settings-4.jpg)

[![Settings 5, light, original and Fuju](contact-sheets/linux-x11-light-settings-5.jpg)](contact-sheets/linux-x11-light-settings-5.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| General | [Original](linux-x11/light/gpui/settings-general.png) | [Fuju](linux-x11/light/fuju/settings-general.png) | 13.63% | 4.11 |
| Remote | [Original](linux-x11/light/gpui/settings-remote.png) | [Fuju](linux-x11/light/fuju/settings-remote.png) | 7.88% | 2.21 |
| Shared spaces | [Original](linux-x11/light/gpui/settings-spaces.png) | [Fuju](linux-x11/light/fuju/settings-spaces.png) | 6.98% | 2.15 |
| Machine group | [Original](linux-x11/light/gpui/settings-group.png) | [Fuju](linux-x11/light/fuju/settings-group.png) | 6.98% | 2.15 |
| Traverse | [Original](linux-x11/light/gpui/settings-traverse.png) | [Fuju](linux-x11/light/fuju/settings-traverse.png) | 8.43% | 2.80 |
| Threads | [Original](linux-x11/light/gpui/settings-threads.png) | [Fuju](linux-x11/light/fuju/settings-threads.png) | 24.42% | 9.30 |
| Project thread rules | [Original](linux-x11/light/gpui/settings-project-thread-rules.png) | [Fuju](linux-x11/light/fuju/settings-project-thread-rules.png) | 33.50% | 10.56 |
| Control | [Original](linux-x11/light/gpui/settings-control.png) | [Fuju](linux-x11/light/fuju/settings-control.png) | 19.46% | 6.61 |
| Collaboration | [Original](linux-x11/light/gpui/settings-collaboration.png) | [Fuju](linux-x11/light/fuju/settings-collaboration.png) | 17.72% | 6.13 |
| Harnesses | [Original](linux-x11/light/gpui/settings-harnesses.png) | [Fuju](linux-x11/light/fuju/settings-harnesses.png) | 13.29% | 3.74 |
| Harness installation | [Original](linux-x11/light/gpui/settings-harness-install.png) | [Fuju](linux-x11/light/fuju/settings-harness-install.png) | 23.71% | 3.85 |
| Harness account | [Original](linux-x11/light/gpui/settings-harness-account.png) | [Fuju](linux-x11/light/fuju/settings-harness-account.png) | 31.73% | 7.04 |
| ACP marketplace | [Original](linux-x11/light/gpui/settings-acp-marketplace.png) | [Fuju](linux-x11/light/fuju/settings-acp-marketplace.png) | 25.77% | 4.86 |
| Git platforms | [Original](linux-x11/light/gpui/settings-git-platforms.png) | [Fuju](linux-x11/light/fuju/settings-git-platforms.png) | 24.20% | 6.98 |
| Connect a Git host | [Original](linux-x11/light/gpui/settings-git-host.png) | [Fuju](linux-x11/light/fuju/settings-git-host.png) | 66.52% | 6.86 |
| Paused Forgejo host | [Original](linux-x11/light/gpui/settings-host-managed.png) | [Fuju](linux-x11/light/fuju/settings-host-managed.png) | 33.06% | 10.10 |
| Add Git platform | [Original](linux-x11/light/gpui/settings-add-git-platform.png) | [Fuju](linux-x11/light/fuju/settings-add-git-platform.png) | 64.74% | 6.52 |
| Usage | [Original](linux-x11/light/gpui/settings-usage.png) | [Fuju](linux-x11/light/fuju/settings-usage.png) | 16.47% | 4.59 |
| Plugins | [Original](linux-x11/light/gpui/settings-plugins.png) | [Fuju](linux-x11/light/fuju/settings-plugins.png) | 46.95% | 8.69 |
| Archived threads | [Original](linux-x11/light/gpui/settings-archived.png) | [Fuju](linux-x11/light/fuju/settings-archived.png) | 4.66% | 2.10 |
| New collaboration | [Original](linux-x11/light/gpui/settings-new-collaboration.png) | [Fuju](linux-x11/light/fuju/settings-new-collaboration.png) | 33.70% | 10.14 |
| Edit a collaboration | Missing | [Fuju](linux-x11/light/fuju/settings-edit-collaboration.png) | — | — |
| Collaboration model guide | Missing | [Fuju](linux-x11/light/fuju/settings-model-guide.png) | — | — |
| Plugin catalog | [Original](linux-x11/light/gpui/settings-browse-plugins.png) | [Fuju](linux-x11/light/fuju/settings-browse-plugins.png) | 81.58% | 5.77 |
| Custom ACP harness | [Original](linux-x11/light/gpui/settings-acp-custom.png) | [Fuju](linux-x11/light/fuju/settings-acp-custom.png) | 26.52% | 4.77 |
| Computer use | [Original](linux-x11/light/gpui/settings-computer-use.png) | [Fuju](linux-x11/light/fuju/settings-computer-use.png) | 15.05% | 4.53 |
| Preview | [Original](linux-x11/light/gpui/settings-preview.png) | [Fuju](linux-x11/light/fuju/settings-preview.png) | 9.54% | 2.92 |
| Maintenance | [Original](linux-x11/light/gpui/settings-maintenance.png) | [Fuju](linux-x11/light/fuju/settings-maintenance.png) | 33.49% | 8.80 |

#### Dialogs

[![Dialogs 1, light, original and Fuju](contact-sheets/linux-x11-light-dialogs-1.jpg)](contact-sheets/linux-x11-light-dialogs-1.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Legacy migration in progress | [Original](linux-x11/light/gpui/migration-progress.png) | [Fuju](linux-x11/light/fuju/migration-progress.png) | 8.09% | 1.30 |
| Legacy migration failure | [Original](linux-x11/light/gpui/migration-failure.png) | [Fuju](linux-x11/light/fuju/migration-failure.png) | 8.16% | 1.47 |
| Archive confirmation | [Original](linux-x11/light/gpui/archive-confirmation.png) | [Fuju](linux-x11/light/fuju/archive-confirmation.png) | 17.75% | 2.82 |
| Restore defaults confirmation | [Original](linux-x11/light/gpui/settings-restore-confirmation.png) | [Fuju](linux-x11/light/fuju/settings-restore-confirmation.png) | 68.42% | 7.89 |

### Dark

#### Workspace

[![Workspace 1, dark, original and Fuju](contact-sheets/linux-x11-dark-workspace-1.jpg)](contact-sheets/linux-x11-dark-workspace-1.jpg)

[![Workspace 2, dark, original and Fuju](contact-sheets/linux-x11-dark-workspace-2.jpg)](contact-sheets/linux-x11-dark-workspace-2.jpg)

[![Workspace 3, dark, original and Fuju](contact-sheets/linux-x11-dark-workspace-3.jpg)](contact-sheets/linux-x11-dark-workspace-3.jpg)

[![Workspace 4, dark, original and Fuju](contact-sheets/linux-x11-dark-workspace-4.jpg)](contact-sheets/linux-x11-dark-workspace-4.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Populated conversation | [Original](linux-x11/dark/gpui/chat.png) | [Fuju](linux-x11/dark/fuju/chat.png) | 15.30% | 3.29 |
| Conversation with linked work | [Original](linux-x11/dark/gpui/chat-linked.png) | [Fuju](linux-x11/dark/fuju/chat-linked.png) | 16.44% | 4.05 |
| Eight activity cards (1500 × 1000) | [Original](linux-x11/dark/gpui/workspace-activity.png) | [Fuju](linux-x11/dark/fuju/workspace-activity.png) | 25.97% | 8.38 |
| Existing empty thread | [Original](linux-x11/dark/gpui/empty.png) | [Fuju](linux-x11/dark/fuju/empty.png) | 13.22% | 1.62 |
| Welcome | [Original](linux-x11/dark/gpui/empty-no-project.png) | [Fuju](linux-x11/dark/fuju/empty-no-project.png) | 13.79% | 2.18 |
| New thread | [Original](linux-x11/dark/gpui/draft.png) | [Fuju](linux-x11/dark/fuju/draft.png) | 15.89% | 3.89 |
| Question | [Original](linux-x11/dark/gpui/question.png) | [Fuju](linux-x11/dark/fuju/question.png) | 32.59% | 6.36 |
| Expanded work log | [Original](linux-x11/dark/gpui/worklog-expanded.png) | [Fuju](linux-x11/dark/fuju/worklog-expanded.png) | 24.67% | 6.53 |
| Queued messages | [Original](linux-x11/dark/gpui/queue.png) | [Fuju](linux-x11/dark/fuju/queue.png) | 16.74% | 4.37 |
| Work log | [Original](linux-x11/dark/gpui/worklog.png) | [Fuju](linux-x11/dark/fuju/worklog.png) | 25.50% | 5.86 |
| Approval | [Original](linux-x11/dark/gpui/approval.png) | [Fuju](linux-x11/dark/fuju/approval.png) | 29.53% | 6.46 |
| Markdown | [Original](linux-x11/dark/gpui/markdown.png) | [Fuju](linux-x11/dark/fuju/markdown.png) | 19.81% | 5.35 |
| Command palette | [Original](linux-x11/dark/gpui/palette.png) | [Fuju](linux-x11/dark/fuju/palette.png) | 13.57% | 1.97 |
| Grouped sidebar | [Original](linux-x11/dark/gpui/sidebar-grouped.png) | [Fuju](linux-x11/dark/fuju/sidebar-grouped.png) | 15.30% | 3.28 |
| Flat sidebar | [Original](linux-x11/dark/gpui/sidebar-flat.png) | [Fuju](linux-x11/dark/fuju/sidebar-flat.png) | 10.77% | 3.46 |
| Collapsed sidebar | [Original](linux-x11/dark/gpui/sidebar-collapsed.png) | [Fuju](linux-x11/dark/fuju/sidebar-collapsed.png) | 9.36% | 2.59 |
| Settled threads folded | [Original](linux-x11/dark/gpui/sidebar-settled-folded.png) | [Fuju](linux-x11/dark/fuju/sidebar-settled-folded.png) | 10.43% | 3.19 |
| Project folded | [Original](linux-x11/dark/gpui/sidebar-project-folded.png) | [Fuju](linux-x11/dark/fuju/sidebar-project-folded.png) | 9.96% | 2.99 |
| Split right | [Original](linux-x11/dark/gpui/panes-columns.png) | [Fuju](linux-x11/dark/fuju/panes-columns.png) | 16.32% | 3.84 |
| Split down | [Original](linux-x11/dark/gpui/panes-rows.png) | [Fuju](linux-x11/dark/fuju/panes-rows.png) | 22.50% | 3.99 |
| Model menu | [Original](linux-x11/dark/gpui/composer-models.png) | [Fuju](linux-x11/dark/fuju/composer-models.png) | 12.88% | 2.56 |
| Permission menu | [Original](linux-x11/dark/gpui/composer-permissions.png) | [Fuju](linux-x11/dark/fuju/composer-permissions.png) | 15.60% | 4.41 |
| Project menu | [Original](linux-x11/dark/gpui/project-menu.png) | [Fuju](linux-x11/dark/fuju/project-menu.png) | 16.68% | 4.56 |

#### Machines

[![Machines 1, dark, original and Fuju](contact-sheets/linux-x11-dark-machines-1.jpg)](contact-sheets/linux-x11-dark-machines-1.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Machines | [Original](linux-x11/dark/gpui/machines.png) | [Fuju](linux-x11/dark/fuju/machines.png) | 9.19% | 1.88 |
| Pairing form | [Original](linux-x11/dark/gpui/pair.png) | [Fuju](linux-x11/dark/fuju/pair.png) | 8.84% | 2.29 |
| Saved two-machine group | [Original](linux-x11/dark/gpui/machines-saved-group.png) | [Fuju](linux-x11/dark/fuju/machines-saved-group.png) | 19.01% | 3.41 |
| Group workspace | [Original](linux-x11/dark/gpui/sidebar-machine-group.png) | [Fuju](linux-x11/dark/fuju/sidebar-machine-group.png) | 7.34% | 0.51 |

#### Tools

[![Tools 1, dark, original and Fuju](contact-sheets/linux-x11-dark-tools-1.jpg)](contact-sheets/linux-x11-dark-tools-1.jpg)

[![Tools 2, dark, original and Fuju](contact-sheets/linux-x11-dark-tools-2.jpg)](contact-sheets/linux-x11-dark-tools-2.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Changes | [Original](linux-x11/dark/gpui/diff.png) | [Fuju](linux-x11/dark/fuju/diff.png) | 54.00% | 4.31 |
| Expanded changes | [Original](linux-x11/dark/gpui/diff-expanded.png) | [Fuju](linux-x11/dark/fuju/diff-expanded.png) | 79.88% | 8.49 |
| Commit dialog | [Original](linux-x11/dark/gpui/git-commit.png) | [Fuju](linux-x11/dark/fuju/git-commit.png) | 21.66% | 3.43 |
| Plan | [Original](linux-x11/dark/gpui/plan.png) | [Fuju](linux-x11/dark/fuju/plan.png) | 54.00% | 3.78 |
| Plan with linked work | [Original](linux-x11/dark/gpui/plan-linked.png) | [Fuju](linux-x11/dark/fuju/plan-linked.png) | 56.60% | 4.71 |
| Changes with linked work | [Original](linux-x11/dark/gpui/diff-linked.png) | [Fuju](linux-x11/dark/fuju/diff-linked.png) | 58.64% | 5.28 |
| Terminal | [Original](linux-x11/dark/gpui/terminal.png) | [Fuju](linux-x11/dark/fuju/terminal.png) | 57.32% | 4.76 |
| Subagents | [Original](linux-x11/dark/gpui/agents.png) | [Fuju](linux-x11/dark/fuju/agents.png) | 56.16% | 5.25 |
| Pull requests | [Original](linux-x11/dark/gpui/pull-requests.png) | [Fuju](linux-x11/dark/fuju/pull-requests.png) | 54.00% | 4.36 |
| Linked pull requests | [Original](linux-x11/dark/gpui/pull-requests-linked.png) | [Fuju](linux-x11/dark/fuju/pull-requests-linked.png) | 56.41% | 4.88 |
| Pull request detail | [Original](linux-x11/dark/gpui/pull-request-detail.png) | [Fuju](linux-x11/dark/fuju/pull-request-detail.png) | 56.41% | 6.24 |
| Preview | [Original](linux-x11/dark/gpui/preview.png) | [Fuju](linux-x11/dark/fuju/preview.png) | 12.06% | 9.92 |

#### Settings

[![Settings 1, dark, original and Fuju](contact-sheets/linux-x11-dark-settings-1.jpg)](contact-sheets/linux-x11-dark-settings-1.jpg)

[![Settings 2, dark, original and Fuju](contact-sheets/linux-x11-dark-settings-2.jpg)](contact-sheets/linux-x11-dark-settings-2.jpg)

[![Settings 3, dark, original and Fuju](contact-sheets/linux-x11-dark-settings-3.jpg)](contact-sheets/linux-x11-dark-settings-3.jpg)

[![Settings 4, dark, original and Fuju](contact-sheets/linux-x11-dark-settings-4.jpg)](contact-sheets/linux-x11-dark-settings-4.jpg)

[![Settings 5, dark, original and Fuju](contact-sheets/linux-x11-dark-settings-5.jpg)](contact-sheets/linux-x11-dark-settings-5.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| General | [Original](linux-x11/dark/gpui/settings-general.png) | [Fuju](linux-x11/dark/fuju/settings-general.png) | 9.83% | 3.79 |
| Remote | [Original](linux-x11/dark/gpui/settings-remote.png) | [Fuju](linux-x11/dark/fuju/settings-remote.png) | 5.27% | 2.30 |
| Shared spaces | [Original](linux-x11/dark/gpui/settings-spaces.png) | [Fuju](linux-x11/dark/fuju/settings-spaces.png) | 4.41% | 2.16 |
| Machine group | [Original](linux-x11/dark/gpui/settings-group.png) | [Fuju](linux-x11/dark/fuju/settings-group.png) | 4.41% | 2.16 |
| Traverse | [Original](linux-x11/dark/gpui/settings-traverse.png) | [Fuju](linux-x11/dark/fuju/settings-traverse.png) | 6.35% | 2.94 |
| Threads | [Original](linux-x11/dark/gpui/settings-threads.png) | [Fuju](linux-x11/dark/fuju/settings-threads.png) | 22.47% | 8.75 |
| Project thread rules | [Original](linux-x11/dark/gpui/settings-project-thread-rules.png) | [Fuju](linux-x11/dark/fuju/settings-project-thread-rules.png) | 28.62% | 5.55 |
| Control | [Original](linux-x11/dark/gpui/settings-control.png) | [Fuju](linux-x11/dark/fuju/settings-control.png) | 16.81% | 6.06 |
| Collaboration | [Original](linux-x11/dark/gpui/settings-collaboration.png) | [Fuju](linux-x11/dark/fuju/settings-collaboration.png) | 14.81% | 5.72 |
| Harnesses | [Original](linux-x11/dark/gpui/settings-harnesses.png) | [Fuju](linux-x11/dark/fuju/settings-harnesses.png) | 9.86% | 3.62 |
| Harness installation | [Original](linux-x11/dark/gpui/settings-harness-install.png) | [Fuju](linux-x11/dark/fuju/settings-harness-install.png) | 14.26% | 2.94 |
| Harness account | [Original](linux-x11/dark/gpui/settings-harness-account.png) | [Fuju](linux-x11/dark/fuju/settings-harness-account.png) | 22.68% | 5.36 |
| ACP marketplace | [Original](linux-x11/dark/gpui/settings-acp-marketplace.png) | [Fuju](linux-x11/dark/fuju/settings-acp-marketplace.png) | 16.39% | 3.61 |
| Git platforms | [Original](linux-x11/dark/gpui/settings-git-platforms.png) | [Fuju](linux-x11/dark/fuju/settings-git-platforms.png) | 21.22% | 6.52 |
| Connect a Git host | [Original](linux-x11/dark/gpui/settings-git-host.png) | [Fuju](linux-x11/dark/fuju/settings-git-host.png) | 22.96% | 4.80 |
| Paused Forgejo host | [Original](linux-x11/dark/gpui/settings-host-managed.png) | [Fuju](linux-x11/dark/fuju/settings-host-managed.png) | 27.30% | 6.10 |
| Add Git platform | [Original](linux-x11/dark/gpui/settings-add-git-platform.png) | [Fuju](linux-x11/dark/fuju/settings-add-git-platform.png) | 21.89% | 4.48 |
| Usage | [Original](linux-x11/dark/gpui/settings-usage.png) | [Fuju](linux-x11/dark/fuju/settings-usage.png) | 13.41% | 4.29 |
| Plugins | [Original](linux-x11/dark/gpui/settings-plugins.png) | [Fuju](linux-x11/dark/fuju/settings-plugins.png) | 42.54% | 8.82 |
| Archived threads | [Original](linux-x11/dark/gpui/settings-archived.png) | [Fuju](linux-x11/dark/fuju/settings-archived.png) | 3.06% | 2.24 |
| New collaboration | [Original](linux-x11/dark/gpui/settings-new-collaboration.png) | [Fuju](linux-x11/dark/fuju/settings-new-collaboration.png) | 24.67% | 10.29 |
| Edit a collaboration | Missing | [Fuju](linux-x11/dark/fuju/settings-edit-collaboration.png) | — | — |
| Collaboration model guide | Missing | [Fuju](linux-x11/dark/fuju/settings-model-guide.png) | — | — |
| Plugin catalog | [Original](linux-x11/dark/gpui/settings-browse-plugins.png) | [Fuju](linux-x11/dark/fuju/settings-browse-plugins.png) | 21.29% | 5.20 |
| Custom ACP harness | [Original](linux-x11/dark/gpui/settings-acp-custom.png) | [Fuju](linux-x11/dark/fuju/settings-acp-custom.png) | 17.26% | 4.18 |
| Computer use | [Original](linux-x11/dark/gpui/settings-computer-use.png) | [Fuju](linux-x11/dark/fuju/settings-computer-use.png) | 13.99% | 4.67 |
| Preview | [Original](linux-x11/dark/gpui/settings-preview.png) | [Fuju](linux-x11/dark/fuju/settings-preview.png) | 6.93% | 2.88 |
| Maintenance | [Original](linux-x11/dark/gpui/settings-maintenance.png) | [Fuju](linux-x11/dark/fuju/settings-maintenance.png) | 30.11% | 7.92 |

#### Dialogs

[![Dialogs 1, dark, original and Fuju](contact-sheets/linux-x11-dark-dialogs-1.jpg)](contact-sheets/linux-x11-dark-dialogs-1.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Legacy migration in progress | [Original](linux-x11/dark/gpui/migration-progress.png) | [Fuju](linux-x11/dark/fuju/migration-progress.png) | 2.78% | 0.77 |
| Legacy migration failure | [Original](linux-x11/dark/gpui/migration-failure.png) | [Fuju](linux-x11/dark/fuju/migration-failure.png) | 2.85% | 0.91 |
| Archive confirmation | [Original](linux-x11/dark/gpui/archive-confirmation.png) | [Fuju](linux-x11/dark/fuju/archive-confirmation.png) | 11.36% | 2.05 |
| Restore defaults confirmation | [Original](linux-x11/dark/gpui/settings-restore-confirmation.png) | [Fuju](linux-x11/dark/fuju/settings-restore-confirmation.png) | 67.97% | 5.55 |

## Linux compact window

### Light

#### Mobile navigation

[![Mobile navigation 1, light, original and Fuju](contact-sheets/linux-compact-light-mobile-navigation-1.jpg)](contact-sheets/linux-compact-light-mobile-navigation-1.jpg)

[![Mobile navigation 2, light, original and Fuju](contact-sheets/linux-compact-light-mobile-navigation-2.jpg)](contact-sheets/linux-compact-light-mobile-navigation-2.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Machines | [Original](linux-compact/light/gpui/machines.png) | [Fuju](linux-compact/light/fuju/machines.png) | 93.13% | 6.34 |
| Pair | [Original](linux-compact/light/gpui/pair.png) | [Fuju](linux-compact/light/fuju/pair.png) | 99.92% | 9.40 |
| Saved machine group | [Original](linux-compact/light/gpui/compact-machines-saved-group.png) | [Fuju](linux-compact/light/fuju/compact-machines-saved-group.png) | 77.31% | 6.93 |
| Machine group workspace | [Original](linux-compact/light/gpui/compact-sidebar-machine-group.png) | Missing | — | — |
| Grouped threads | [Original](linux-compact/light/gpui/threads.png) | [Fuju](linux-compact/light/fuju/threads.png) | 99.98% | 2.49 |
| Flat threads | [Original](linux-compact/light/gpui/threads-flat.png) | [Fuju](linux-compact/light/fuju/threads-flat.png) | 99.98% | 2.77 |
| Thread | [Original](linux-compact/light/gpui/chat.png) | [Fuju](linux-compact/light/fuju/chat.png) | 100.00% | 11.12 |
| Panel | [Original](linux-compact/light/gpui/panel.png) | [Fuju](linux-compact/light/fuju/panel.png) | 99.95% | 7.13 |
| Pull request detail | [Original](linux-compact/light/gpui/pull-request-detail.png) | [Fuju](linux-compact/light/fuju/pull-request-detail.png) | 99.73% | 7.55 |
| Settings | [Original](linux-compact/light/gpui/settings.png) | [Fuju](linux-compact/light/fuju/settings.png) | 42.13% | 7.05 |
| Settings section | [Original](linux-compact/light/gpui/settings-general.png) | [Fuju](linux-compact/light/fuju/settings-general.png) | 54.02% | 10.20 |
| Thread rules | [Original](linux-compact/light/gpui/settings-thread-rules.png) | Missing | — | — |
| Git platform | [Original](linux-compact/light/gpui/settings-source-control-host.png) | Missing | — | — |
| Harness | [Original](linux-compact/light/gpui/settings-harness-detail.png) | Missing | — | — |
| Arrange threads | [Original](linux-compact/light/gpui/arrange.png) | [Fuju](linux-compact/light/fuju/arrange.png) | 99.99% | 6.20 |

### Dark

#### Mobile navigation

[![Mobile navigation 1, dark, original and Fuju](contact-sheets/linux-compact-dark-mobile-navigation-1.jpg)](contact-sheets/linux-compact-dark-mobile-navigation-1.jpg)

[![Mobile navigation 2, dark, original and Fuju](contact-sheets/linux-compact-dark-mobile-navigation-2.jpg)](contact-sheets/linux-compact-dark-mobile-navigation-2.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Machines | [Original](linux-compact/dark/gpui/machines.png) | [Fuju](linux-compact/dark/fuju/machines.png) | 92.93% | 5.76 |
| Pair | [Original](linux-compact/dark/gpui/pair.png) | [Fuju](linux-compact/dark/fuju/pair.png) | 99.82% | 8.00 |
| Saved machine group | [Original](linux-compact/dark/gpui/compact-machines-saved-group.png) | [Fuju](linux-compact/dark/fuju/compact-machines-saved-group.png) | 76.12% | 6.02 |
| Machine group workspace | [Original](linux-compact/dark/gpui/compact-sidebar-machine-group.png) | Missing | — | — |
| Grouped threads | [Original](linux-compact/dark/gpui/threads.png) | [Fuju](linux-compact/dark/fuju/threads.png) | 99.98% | 2.41 |
| Flat threads | [Original](linux-compact/dark/gpui/threads-flat.png) | [Fuju](linux-compact/dark/fuju/threads-flat.png) | 99.98% | 2.67 |
| Thread | [Original](linux-compact/dark/gpui/chat.png) | [Fuju](linux-compact/dark/fuju/chat.png) | 99.72% | 10.77 |
| Panel | [Original](linux-compact/dark/gpui/panel.png) | [Fuju](linux-compact/dark/fuju/panel.png) | 99.99% | 5.30 |
| Pull request detail | Missing | Missing | — | — |
| Settings | [Original](linux-compact/dark/gpui/settings.png) | [Fuju](linux-compact/dark/fuju/settings.png) | 42.68% | 6.94 |
| Settings section | [Original](linux-compact/dark/gpui/settings-general.png) | [Fuju](linux-compact/dark/fuju/settings-general.png) | 54.41% | 8.76 |
| Thread rules | [Original](linux-compact/dark/gpui/settings-thread-rules.png) | [Fuju](linux-compact/dark/fuju/settings-thread-rules.png) | 76.32% | 5.89 |
| Git platform | [Original](linux-compact/dark/gpui/settings-source-control-host.png) | [Fuju](linux-compact/dark/fuju/settings-source-control-host.png) | 87.45% | 10.46 |
| Harness | [Original](linux-compact/dark/gpui/settings-harness-detail.png) | [Fuju](linux-compact/dark/fuju/settings-harness-detail.png) | 67.12% | 12.16 |
| Arrange threads | [Original](linux-compact/dark/gpui/arrange.png) | Missing | — | — |

## Mobile web

### Light

#### Browser routes

[![Browser routes 1, light, original and Fuju](contact-sheets/mobile-web-light-browser-routes-1.jpg)](contact-sheets/mobile-web-light-browser-routes-1.jpg)

[![Browser routes 2, light, original and Fuju](contact-sheets/mobile-web-light-browser-routes-2.jpg)](contact-sheets/mobile-web-light-browser-routes-2.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Sign in to the host | [Original](mobile-web/light/gpui/browser-sign-in.png) | [Fuju](mobile-web/light/fuju/browser-sign-in.png) | 92.15% | 23.91 |
| Workspace | [Original](mobile-web/light/gpui/web-narrow-workspace.png) | [Fuju](mobile-web/light/fuju/web-narrow-workspace.png) | 15.23% | 4.72 |
| Thread | [Original](mobile-web/light/gpui/web-narrow-thread.png) | [Fuju](mobile-web/light/fuju/web-narrow-thread.png) | 22.87% | 2.94 |
| Settings | [Original](mobile-web/light/gpui/web-narrow-settings.png) | [Fuju](mobile-web/light/fuju/web-narrow-settings.png) | 23.66% | 5.41 |
| Command palette | [Original](mobile-web/light/gpui/web-narrow-palette.png) | [Fuju](mobile-web/light/fuju/web-narrow-palette.png) | 54.23% | 5.31 |
| Changes | [Original](mobile-web/light/gpui/web-narrow-diff.png) | [Fuju](mobile-web/light/fuju/web-narrow-diff.png) | 100.00% | 5.37 |
| Plan | [Original](mobile-web/light/gpui/web-narrow-plan.png) | [Fuju](mobile-web/light/fuju/web-narrow-plan.png) | 99.99% | 4.66 |
| Pull requests | [Original](mobile-web/light/gpui/web-narrow-pull-requests.png) | [Fuju](mobile-web/light/fuju/web-narrow-pull-requests.png) | 99.99% | 6.27 |
| Terminal | [Original](mobile-web/light/gpui/web-narrow-terminal.png) | Missing | — | — |

### Dark

#### Browser routes

[![Browser routes 1, dark, original and Fuju](contact-sheets/mobile-web-dark-browser-routes-1.jpg)](contact-sheets/mobile-web-dark-browser-routes-1.jpg)

| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |
| --- | --- | --- | ---: | ---: |
| Sign in to the host | [Original](mobile-web/dark/gpui/browser-sign-in.png) | [Fuju](mobile-web/dark/fuju/browser-sign-in.png) | 100.00% | 23.75 |
| Workspace | [Original](mobile-web/dark/gpui/web-narrow-workspace.png) | [Fuju](mobile-web/dark/fuju/web-narrow-workspace.png) | 12.62% | 4.63 |
| Thread | [Original](mobile-web/dark/gpui/web-narrow-thread.png) | Missing | — | — |
| Settings | Missing | Missing | — | — |
| Command palette | [Original](mobile-web/dark/gpui/web-narrow-palette.png) | Missing | — | — |
| Changes | [Original](mobile-web/dark/gpui/web-narrow-diff.png) | Missing | — | — |
| Plan | [Original](mobile-web/dark/gpui/web-narrow-plan.png) | Missing | — | — |
| Pull requests | [Original](mobile-web/dark/gpui/web-narrow-pull-requests.png) | Missing | — | — |
| Terminal | [Original](mobile-web/dark/gpui/web-narrow-terminal.png) | Missing | — | — |

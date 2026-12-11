# Workspace interaction coverage

## Navigation destinations

The original navigation enum has 12 destinations. Each link opens a full-resolution comparison with GPUI on the left and Fuju on the right. The captured surface is recorded in the [full gallery](gallery.md). [Original navigation definitions](../../crates/ui/src/window_state.rs)

| Original Destination | Original and Fuju |
| --- | --- |
| `Hosts` | [Machines](pr-images/linux-compact/machines.webp) |
| `Pair` | [Pair a machine](pr-images/linux-compact/pair.webp) |
| `Threads` | [Thread list](pr-images/linux-compact/threads.webp) |
| `Thread` | [Open conversation](pr-images/linux-x11/chat.webp) |
| `Panel` | [Panels page](pr-images/linux-compact/panel.webp) |
| `PullRequest` | [Linked pull request detail](pr-images/linux-compact/pull-request-detail.webp) |
| `Settings` | [Settings list](pr-images/linux-compact/settings.webp) |
| `SettingsSection` | [Settings section, General](pr-images/linux-compact/settings-general.webp) |
| `SettingsThreadRules` | [Thread rules](pr-images/linux-compact/settings-thread-rules.webp) |
| `SettingsSourceControlHost` | [Git host settings](pr-images/linux-compact/settings-source-control-host.webp) |
| `SettingsHarness` | [Harness account and settings](pr-images/linux-compact/settings-harness-detail.webp) |
| `ArrangeThreads` | [Arrange threads](pr-images/linux-compact/arrange.webp) |

## Tool panels

| Original NavigationPanel | Original and Fuju |
| --- | --- |
| `Terminal` | [Running terminal](pr-images/linux-x11/terminal.webp) |
| `Diff` | [Repository changes](pr-images/linux-x11/diff-linked.webp) |
| `Plan` | [Current plan](pr-images/linux-x11/plan-linked.webp) |
| `Agents` | [Child agents](pr-images/linux-x11/agents.webp) |
| `PullRequests` | [Linked pull requests](pr-images/linux-x11/pull-requests-linked.webp) |
| `Preview` | [Local HTTP document in embedded WebKit](pr-images/linux-wayland/preview.webp) |

## Conditional interfaces

The initial 216 pairs covered these navigation destinations. The table identifies additional interactions by their original entry points. Platform file choosers, authenticated service results and live transfers depend on their named environments. The [full gallery](gallery.md) lists the current matched captures and their measured differences.

| Area | Screen or control | How to open it | Original implementation |
| --- | --- | --- | --- |
| Workspace | Git operations menu | Open a repository thread and click the arrow beside Commit. Available operations depend on the branch and remote. | [header.rs](../../crates/ui/src/chat/header.rs#L1487) |
| Workspace | Open directory menu | Open a repository thread and click the arrow beside Open. Copy path copies the working directory. | [header.rs](../../crates/ui/src/chat/header.rs#L1623) |
| Workspace | Pane menu | Click the two-column icon at the right of the active pane header. | [header.rs](../../crates/ui/src/chat/header.rs#L124) |
| Workspace | Pane layout and zoom states | Use Ctrl+Alt+3 for one beside two, Ctrl+Alt+4 for the grid, or Ctrl+Shift+Enter in a split to zoom the active pane. Spread agents needs child threads. | [shortcut.rs](../../crates/ui/src/shortcut.rs#L144) |
| Workspace | Thread context menu | Right-click a thread in the project sidebar. | [thread_row.rs](../../crates/ui/src/sidebar/thread_row.rs#L435) |
| Workspace | Thread title edit | Use Rename thread from the sidebar context menu and type a replacement without submitting. | [actions.rs](../../crates/ui/src/sidebar/actions.rs#L159) |
| Workspace | Add project | Use the folder-plus button in the sidebar, or Add project on the empty workspace. | [add_project_dialog.rs](../../crates/ui/src/add_project_dialog.rs#L137) |
| Workspace | Project icon picker | Right-click a project and choose Change project icon. | [project_icon.rs](../../crates/ui/src/project_icon.rs#L92) |
| Workspace | Change project path | Right-click a project and choose Change path. | [change_project_root_dialog.rs](../../crates/ui/src/change_project_root_dialog.rs#L38) |
| Workspace | Missing target directory | Enter a nonexistent path in Change path while moving the existing folder is off, then attempt the change. | [change_project_root_dialog.rs](../../crates/ui/src/change_project_root_dialog.rs#L53) |
| Workspace | Archive all project threads | Right-click a populated project and choose Archive all threads. Leave the confirmation open. | [actions.rs](../../crates/ui/src/sidebar/actions.rs#L560) |
| Workspace | Remove project | Right-click a project and choose Remove project. Leave the confirmation open. | [sidebar.rs](../../crates/ui/src/sidebar.rs#L575) |
| Workspace | Move thread, empty project list | Right-click a thread in a workspace with no other project and choose Move to project. Move is disabled. | [move_thread_dialog.rs](../../crates/ui/src/move_thread_dialog.rs#L29) |
| Workspace | Move thread, available projects | Create a second project, then choose Move to project. Selecting a destination enables Move. | [move_thread_dialog.rs](../../crates/ui/src/move_thread_dialog.rs#L119) |
| Workspace | Move project to another machine | With a second machine in the group, open the project menu and choose Move to machine. Select a target to see the confirmation and progress pages. | [move_project_dialog.rs](../../crates/ui/src/move_project_dialog.rs#L154) |
| Workspace | Import recently used project | Open Add project and select a recent directory which offers conversations to import. The progress dialog opens for the import. | [add_project_dialog.rs](../../crates/ui/src/add_project_dialog.rs#L622) |
| Workspace | Export thread | Use Export as Markdown or Export as Tcode JSONL from a thread menu. The delivery dialog has Copy and Save. | [thread_export.rs](../../crates/ui/src/thread_export.rs#L36) |
| Workspace | Delete thread | Choose Delete from a thread menu. Some threads require a second confirmation. | [sidebar.rs](../../crates/ui/src/sidebar.rs#L1176) |
| Workspace | Fork confirmation | Use Fork from the thread menu or a message action on a forkable turn. | [mod.rs](../../crates/ui/src/chat/mod.rs#L75) |
| Workspace | Rewind sheet | Use Rewind on a user message that has a checkpoint. The sheet offers the applicable rewind modes. | [rewind.rs](../../crates/ui/src/chat/timeline/rewind.rs#L16) |
| Workspace | Thread picker | Use the thread picker opened for a particular host and project. It changes the rows and selected thread in the palette. | [palette.rs](../../crates/ui/src/palette.rs#L384) |
| Composer | Context Window | Click the usage ring between the model and permissions controls. | [context_window.rs](../../crates/ui/src/composer/components/context_window.rs#L263) |
| Composer | Model traits | Click the model trait control with a provider advertising traits. | [pickers.rs](../../crates/ui/src/composer/components/pickers.rs#L361) |
| Composer | Attachment choices | Use + on a platform advertising the photo or file picker. Attach files opens the platform file chooser. | [pickers.rs](../../crates/ui/src/composer/components/pickers.rs#L514) |
| Composer | Overflow actions | Narrow the composer until controls move into its overflow menu, then open it. | [pickers.rs](../../crates/ui/src/composer/components/pickers.rs#L608) |
| Composer | Branch or worktree base | Click the branch name below the input when branch selection is enabled. Draft worktrees can choose their base. | [checkout.rs](../../crates/ui/src/composer/components/checkout.rs#L49) |
| Composer | Checkout location | Begin a draft with a writable project and open the checkout location picker. | [checkout.rs](../../crates/ui/src/composer/components/checkout.rs#L250) |
| Composer | Command, file and skill suggestions | Type /, @ or $ into the input. File matches come from the workspace; skills require an installed skill. | [trigger_menu.rs](../../crates/ui/src/composer/components/trigger_menu.rs#L300) |
| Composer | Large attachment transfer | Attach an image that triggers confirmation for the current route and transport. | [images.rs](../../crates/ui/src/composer/components/images.rs#L132) |
| Composer | Force termination | Use the stop controls while the provider is already stopping. | [force_terminate.rs](../../crates/ui/src/composer/components/force_terminate.rs#L71) |
| Composer | Submit while work is active | Submit a prompt under the provider conditions that trigger the mid-turn confirmation. | [mod.rs](../../crates/ui/src/composer/mod.rs#L986) |
| Conversation | Image viewer | Activate an image in a message, an inline Markdown image, a diagram, an attachment, or the workspace screen rail. | [image_viewer.rs](../../crates/ui/src/image_viewer.rs#L111) |
| Conversation | Stop background work | Use Stop all in the background work controls on a thread with live tasks. | [background.rs](../../crates/ui/src/chat/background.rs#L129) |
| Conversation | Cancel agent | Open Agents and request cancellation of a running child agent. | [agents_panel.rs](../../crates/ui/src/agents_panel.rs#L807) |
| Repository | Link pull request | Open the thread context menu or Pull Requests and choose Link pull request. | [mod.rs](../../crates/ui/src/pull_requests/mod.rs#L2164) |
| Repository | What the agent sees | Open a linked pull request and activate the agent context information control. | [mod.rs](../../crates/ui/src/pull_requests/mod.rs#L1576) |
| Repository | Pull request comment editors | Open the comment composer, a reply, edit your comment, edit the description, or add a file-line comment. Permissions vary by action. | [compose.rs](../../crates/ui/src/pull_requests/compose.rs#L19) |
| Repository | Review and discard review | Start a review from a linked change, open the review sheet, then request discard of a pending review to see the confirmation. | [review.rs](../../crates/ui/src/pull_requests/review.rs#L769) |
| Repository | Reactions and title editor | Use a comment reaction control or the title action on a writable pull request. | [compose.rs](../../crates/ui/src/pull_requests/compose.rs#L49) |
| Repository | Label picker and reviewer picker | Open Labels or Reviewers in the metadata of a pull request with editable metadata. | [meta.rs](../../crates/ui/src/pull_requests/meta.rs#L159) |
| Repository | Merge and auto-merge | Use Merge or Enable auto-merge on a compatible open pull request. | [lifecycle.rs](../../crates/ui/src/pull_requests/lifecycle.rs#L1507) |
| Repository | Close and reopen confirmations | Request Close on an open pull request or Reopen on a closed pull request. | [lifecycle.rs](../../crates/ui/src/pull_requests/lifecycle.rs#L685) |
| Repository | Stack merge, rebase and progress | Open a linked stack and choose Merge stack or Rebase stack. A rebase in progress can be reopened. | [stack.rs](../../crates/ui/src/pull_requests/stack.rs#L2374) |
| Tools | Terminal tab menu | Right-click an existing terminal tab. | [terminal_drawer.rs](../../crates/ui/src/terminal_drawer.rs#L207) |
| Tools | Preview overflow and development servers | Open Preview and use the compact toolbar overflow or its development server action when ports are available. | [preview_panel.rs](../../crates/ui/src/preview_panel.rs#L491) |
| Settings | Control model picker | In Control, remove Every model from a supported harness, then press + in the harness row. | [control.rs](../../crates/ui/src/settings_page/control.rs#L405) |
| Settings | Add plugin marketplace and add plugin package | Open Plugins on a capable provider, then use the corresponding add-source action. The two source kinds use different fields. | [plugins_settings.rs](../../crates/ui/src/plugins_settings.rs#L500) |
| Settings | Plugin challenge | Continue a plugin operation that yields a host challenge. The dialog depends on the actual challenge. | [plugins_settings.rs](../../crates/ui/src/plugins_settings.rs#L427) |
| Settings | Remove custom ACP agent | Create a test custom ACP agent in Harnesses, then invoke its removal action. | [actions.rs](../../crates/ui/src/harness_dialog/actions.rs#L130) |
| Settings | Delete harness account and sign out | Open an additional account in Harnesses and choose Delete. Sign out requires an authenticated account. | [actions.rs](../../crates/ui/src/harness_dialog/actions.rs#L161) |
| Settings | Provider login | Open a harness account and start an available sign-in method to see its authentication sheet. | [provider_login_dialog.rs](../../crates/ui/src/provider_login_dialog.rs#L43) |
| Settings | Disconnect or remove a Git platform | Open a connected Git host and choose Disconnect, or choose Remove on a removable configured host. | [host.rs](../../crates/ui/src/source_control_settings/host.rs#L206) |
| Settings | Delete archived threads | Open Archived threads and choose Delete on one thread or Delete all. The published restore confirmation exercises a different action. | [archived.rs](../../crates/ui/src/settings_page/archived.rs#L249) |
| Machines | Saved machine menu and remove machine | Use the trailing actions control on a saved machine, then request Remove. | [group.rs](../../crates/ui/src/remote/group.rs#L103) |
| Machines | Create group and join group | Open machine group settings and select Create or Join. Entering an invitation uses the Join dialog. | [group.rs](../../crates/ui/src/remote/group.rs#L599) |
| Machines | Edit machine label | Use the label or rename action for a machine in the machine group settings. | [group.rs](../../crates/ui/src/remote/group.rs#L665) |
| Machines | Restrict access, remove a group machine, or leave the group | Change a member to a restricted access level, choose Remove on a group member, or use Leave group on a joined machine. | [group.rs](../../crates/ui/src/remote/group.rs#L707) |
| Machines | Revoke a remote device | Open remote access, then use Revoke for a paired device. | [access.rs](../../crates/ui/src/remote/access.rs#L265) |
| Machines | Create or share a Space | Use Create space in Spaces, or Share in a new space on a project. A successful share opens the invitation dialog. | [spaces.rs](../../crates/ui/src/remote/spaces.rs#L736) |
| Machines | Space detail, rename, delete and remove member | Open an existing Space, then its rename, delete or member removal action. A member is required for the latter. | [spaces.rs](../../crates/ui/src/remote/spaces.rs#L1921) |
| Machines | Invalid pairing invitation | Open Pair and submit a malformed invitation. The entry screen and the validation error are different states. | [pairing.rs](../../crates/ui/src/pairing.rs#L22) |
| Machines | Remote editor confirmation | Choose the remote editor action for a thread on another host. Confirmation depends on the target and its availability. | [mod.rs](../../crates/ui/src/remote/mod.rs#L229) |
| Desktop | Quit during active work | Request application quit while a thread has live work. Cancel returns to the current thread. | [main.rs](../../crates/app/src/main.rs#L107) |

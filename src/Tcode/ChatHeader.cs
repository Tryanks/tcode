using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private const float ChatHeaderHeight = 52;

    private sealed class ChatHeader(Workspace chat, Workspace owner, Pane slot, Func<bool, List<MenuEntry>> paneMenus) : Component
    {
        private readonly Signal<float> measuredWidth = new(0);
        private float nextWidth;

        protected override Size MeasureContent(LayoutPass pass, in Constraints constraints, in Edges padding)
        {
            var extent = base.MeasureContent(pass, constraints, padding);
            if (extent.Width != nextWidth && WindowHost is { } host)
            {
                nextWidth = extent.Width;
                host.AppWindow.Post(() => { if (IsMounted) measuredWidth.Value = nextWidth; });
            }
            return extent;
        }

        private Node menuAnchor = null!;
        private MenuEntry[] menuActions = [];
        private string? menuSession;

        private void ShowMenu(MenuEntry[] items, Point point)
        {
            menuSession = chat.SessionId;
            menuActions = items;
            MenuBehaviour.Of(menuAnchor)!.OpenAt(point);
        }

        private Node HeaderMenu(Node button, MenuEntry[] items)
        {
            if (OperatingSystem.IsBrowser()) return WindowMenuAnchor.Attach(button, items);
            return button.Semantics(s => s.HasPopup(PopupKind.Menu)).Clickable(() =>
            {
                var bounds = button.BoundsInWindow;
                ShowMenu(items, new Point(bounds.X, bounds.Bottom));
            });
        }

        protected override Node Build()
        {
            menuAnchor = Spacer().MenuFlyout(() => menuActions).Role(SemanticRole.GenericContainer)
                .Focusable(false).Width(0).Height(0);
            Effect.Start(() =>
            {
                string id = chat.SessionId;
                if (menuSession != null && menuSession != id) MenuBehaviour.Of(menuAnchor)?.Close();
            });
            Effect.Start(UpdateActions);
            var header = Dynamic(() =>
            {
                _ = chat.LanguageRevision;
                if (!Design.Compact) return Desktop();
                var (title, _, project) = Heading();
                return Compact(title, project);
            }).Height(ChatHeaderHeight).AlignSelf(Align.Stretch);
            return Column(header, menuAnchor).Height(ChatHeaderHeight).AlignSelf(Align.Stretch);
        }

        private readonly record struct ToolsAvailable(bool Terminal, bool Agents, bool Preview, bool PullRequests, bool Spread);
        private readonly Signal<ToolsAvailable> available = new(default);
        private readonly Signal<GitControls?> git = new(null);
        private readonly Signal<string?> editor = new(null);

        private void UpdateActions()
        {
            _ = owner.IndexRevision;
            _ = chat.Revision;
            _ = chat.ToolRevision;
            available.Value = new(chat.ToolAllowed("terminals"), chat.AgentRoster().Count > 0,
                chat.PreviewEnabled && chat.ToolAllowed("preview"), ToolItems(chat.SessionMeta?["pull_requests"]).Any(),
                owner.CanSpread(slot));
            editor.Value = chat.CanOpenEditor ? chat.EditorDirectory : null;
            var next = !chat.ViewOnly && chat.gitStatus?["status"] is { } status ? GitActions(status) : null;
            var previous = git.Peek();
            if (next?.Primary != previous?.Primary || next != null && !next.Menu.SequenceEqual(previous!.Menu))
                git.Value = next;
        }

        private (string Title, bool Draft, JsonNode? Project) Heading()
        {
            _ = owner.IndexRevision;
            _ = chat.Revision;
            var state = chat.SessionStatus;
            bool draft = (bool?)state?["draft"] == true;
            string title = draft ? chat.L("chat.new_thread") : (string?)state?["title"] ?? (string?)chat.SessionMeta?["title"] ?? chat.L("chat.no_active_thread");
            var projectId = (string?)state?["project_id"] ?? (string?)chat.SessionMeta?["project_id"];
            return (title, draft, projectId != null ? chat.Common.Projects.GetValueOrDefault(projectId) : null);
        }

        private Node Compact(string title, JsonNode? project)
        {
            var lead = chat.LeadLink();
            string backLabel = lead?.Title ?? chat.L("mobile.threads");
            string action = lead == null ? backLabel : chat.L("agents.back_to_parent").Replace("%{title}", backLabel);
            var back = Row(Design.Icon("chevron-left", 16),
                    Show(() => owner.window.Size.Width >= 360, () => Text(backLabel).FontSize(16).LineHeight(24).MaxLines(1).MinWidth(0).Grow()))
                .Gap(6).Padding(10, 0).Width(SideWidth).Height(44).AlignItems(Align.Center).CornerRadius(8).Clip()
                .Focusable().Clickable(chat.FollowLead).Role(SemanticRole.Button).AccessibleName(action).TestId("compact-back");
            var tools = Design.IconButton("panel-right", chat.L("chat.panels"), chat.OpenCompactPanels, 16, 44)
                .TestId("compact-panels");
            var heading = Column(Text(title).FontSize(16).LineHeight(24).FontWeight(500).MaxLines(1).TestId("header-thread-title"))
                .MinWidth(0).Grow().Clip().AlignItems(Align.Center);
            if ((string?)project?["name"] is { } projectName)
                heading.Add(Text(projectName).FontSize(14).LineHeight(20).Foreground(Design.Muted).MaxLines(1));
            float SideWidth() => Math.Clamp(owner.window.Size.Width * .27f, 92, 156);
            return Column(Row(back, heading,
                    Row(Design.IconButton("search", chat.L("palette.actions"), owner.OpenPalette, 16, 44), tools)
                        .Width(SideWidth).Gap(4).Justify(Justify.End)).Padding(8, 0).AlignItems(Align.Center).Grow(),
                Spacer().Height(1).Background(Design.Border)).AlignItems(Align.Stretch).Height(ChatHeaderHeight);
        }

        private IEnumerable<(string Mode, string Icon, string Key)> Tools()
        {
            var shown = available.Value;
            if (shown.Terminal) yield return ("terminal", "panel-bottom", "chat.toggle_terminal");
            yield return ("tasks", "map", "chat.toggle_tasks");
            if (shown.Agents)
                yield return ("agents", "users", "agents.toggle");
            if (shown.Preview) yield return ("preview", "globe", "chat.toggle_preview");
            yield return ("diff", "panel-right", "chat.toggle_diff");
            if (shown.PullRequests)
                yield return ("pull_requests", "git-pull-request", "pull_requests.toggle");
        }

        private IEnumerable<MenuEntry> ToolMenu() => Tools().Select(tool =>
            MenuFlyoutItem(chat.L(tool.Key), WindowMenuAnchor.Action(chat.window, () => chat.ToggleTool(tool.Mode))));

        private MenuEntry[] TitleMenu(string title, bool draft)
        {
            string session = chat.SessionId;
            var items = new List<MenuEntry>();
            bool CanChangeThread() => !chat.ViewOnly && chat.SessionId == session &&
                !Entries((chat.paneOwner ?? chat).projectMoves?["moving"]).Any(move =>
                    (string?)move["project_id"] == (string?)chat.SessionMeta?["project_id"]);
            void Add(string key, Action select, Func<bool>? enabled = null) => items.Add(MenuFlyoutItem(chat.L(key),
                WindowMenuAnchor.Action(chat.window, select), isEnabled: enabled));
            void Copy(string text)
            {
                if (chat.window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(text);
            }
            if (!string.IsNullOrEmpty(title)) Add("chat.copy_title", () => Copy(title));
            var meta = chat.SessionMeta;
            if (!chat.ViewOnly || chat.SessionStatus?["injected_tools"] != null)
            {
                if (items.Count != 0) items.Add(MenuFlyoutSeparator());
                if (!chat.ViewOnly)
                {
                    Add("pull_requests.link_menu", () => _ = chat.PromptPullRequest(session), CanChangeThread);
                    if (!draft && meta != null && meta["worktree"] == null)
                        Add("sidebar.ctx_move_thread", () => _ = chat.MoveThread(meta), CanChangeThread);
                    if (chat.SessionStatus?["control"]?["self_settle"] != null)
                        Add("control.self_settle.revoke", () => chat.Command("revoke_self_settle", SessionFields(session)), CanChangeThread);
                }
                if (chat.SessionStatus?["injected_tools"] != null)
                    Add("pull_requests.agent_sees", () => _ = chat.OpenAgentTools());
            }
            if (chat.EditorDirectory is { } path)
            {
                if (items.Count != 0) items.Add(MenuFlyoutSeparator());
                if (chat.IsLocalHost) Add("chat.open", () => chat.RevealProject(path));
                if (chat.CanOpenEditor)
                    Add(chat.IsLocalHost ? "chat.open_zed" : "chat.open_zed_remote", () => _ = chat.OpenEditor());
                if (chat.IsLocalHost) Add("chat.reveal_in_file_manager", () => chat.RevealProject(path));
                if (chat.IsLocalHost || chat.CanOpenEditor) items.Add(MenuFlyoutSeparator());
                Add("chat.copy_path", () => Copy(path));
            }
            return items.ToArray();
        }

        private Node Desktop()
        {
            bool session = chat.SessionId.Length > 0;
            float caption = chat.HasCaption && !chat.SideDockOpen ? Design.CaptionWidth : 0;
            float inset = chat.WindowInset;
            float width = measuredWidth.Value - caption - inset;
            bool overflow = width > 0 && width < 490;
            bool labels = width >= 730;
            var bar = Row().Height(ChatHeaderHeight).Padding(Math.Max(8, inset), 0, caption > 0 ? 0 : 8, 0).Gap(4)
                .AlignItems(Align.Center);
            bar.Add(Design.IconButton(owner.SidebarHidden ? "panel-left-open" : "panel-left",
                chat.L(owner.SidebarHidden ? "sidebar.expand" : "sidebar.collapse"), owner.ToggleSidebar, 14, 24));
            bar.Add(Dynamic(() => ThreadPath(session)).Grow().MinWidth(0));
            if (session) bar.Add(Dynamic(() => git.Value is { } actions ? Git(actions, labels) : null));
            var menu = Design.IconButton(overflow ? "ellipsis" : "columns-2",
                chat.L(overflow ? "chat.header_more" : "panes.menu"), () => { }, 14, 24)
                .TestId("pane-menu-" + slot.Id);
            if (session && !overflow)
            {
                bar.Add(Dynamic(() => Editor(labels)));
                foreach (var tool in Tools())
                {
                    var control = Design.IconButton(tool.Icon, chat.L(tool.Key), () => chat.ToggleTool(tool.Mode), 14, 24);
                    control.Semantics(s => s.Toggled(chat.IsToolOpen(tool.Mode)));
                    if (chat.IsToolOpen(tool.Mode)) control.Background(Design.Active);
                    if (tool.Mode == "terminal") control.TestId("toggle-terminal-dock");
                    if (tool.Mode == "diff") control.TestId("open-tools-dock");
                    bar.Add(control);
                }
            }
            var paneMenu = paneMenus(available.Value.Spread);
            var entries = overflow && session ? ToolMenu().Concat(paneMenu).ToArray() : paneMenu.ToArray();
            slot.FocusTarget = menu;
            if (session || owner.MultiplePanes) bar.Add(HeaderMenu(menu, entries));
            if (owner.MultiplePanes)
                bar.Add(Design.IconButton("close", chat.L("panes.close"), () =>
                {
                    owner.ActivePaneId = slot.Id;
                    owner.CloseActivePane(false);
                }, 14, 24));
            if (caption > 0) bar.Add(Design.Caption());
            return bar;
        }

        private Node ThreadPath(bool session)
        {
            var (title, draft, project) = Heading();
            var path = Row().Gap(6).AlignItems(Align.Center).MinWidth(0).Grow().Clip().WindowDrag();
            if (owner.SharedArea && owner.HostLabel?.Invoke() is { } machine)
                path.Add(Text(machine).MaxLines(1).MaxWidth(98).FontSize(12).Foreground(Design.Muted)
                    .ToolTip(machine).TestId("pane-host-" + owner.HostId));
            if (chat.LeadLink() is { } lead)
                path.Add(Design.IconButton("corner-left-up", chat.L("agents.back_to_parent").Replace("%{title}", lead.Title),
                    chat.FollowLead, 14, 24).TestId("thread-back-to-parent"));
            if ((string?)project?["name"] is { } name)
            {
                path.Add(chat.ProjectArtwork(project, 16));
                path.Add(Text((bool?)project["quick_chat"] == true ? chat.L("sidebar.quick_chat") : name).FontSize(16).FontWeight(500).MaxLines(1).MaxWidth(200));
                path.Add(Text("/").FontSize(16).Foreground(Design.Muted));
            }
            var label = Text(title).TestId("header-thread-title").MaxLines(1).FontSize(16).FontWeight(500)
                .Foreground(draft || !session ? Design.Muted : Design.Ink).MinWidth(0);
            if (session)
                label.OnContextRequested(e =>
                {
                    var bounds = label.BoundsInWindow;
                    ShowMenu(TitleMenu(title, draft), e.Position ?? new Point(bounds.X, bounds.Bottom));
                    e.Handled = true;
                });
            path.Add(label);
            return path;
        }

        private Node? Editor(bool labels)
        {
            if (editor.Value is not { } directory) return null;
            string open = chat.L(chat.IsLocalHost ? "chat.open_zed" : "chat.open_zed_remote");
            MenuEntry Item(string label, Action action) => MenuFlyoutItem(label, WindowMenuAnchor.Action(chat.window, action));
            return Segments("external-link", chat.L("chat.open"), labels, true, () => _ = chat.OpenEditor(),
            [
                Item(open, () => _ = chat.OpenEditor()),
                Item(chat.L("chat.reveal_in_file_manager"), () => chat.RevealProject(directory)),
                Item(chat.L("chat.copy_path"), () =>
                {
                    if (chat.window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(directory);
                })
            ]);
        }

        private GitControls GitActions(JsonNode status) =>
            GitControls.For(status, ToolBool(chat.gitStatus, "busy"), chat.ToolAllowed("git_remote"));

        private Node Git(GitControls actions, bool labels)
        {
            var action = actions.Primary;
            string Explain(GitChoice item) => item.Hint == null ? chat.L(item.Label) :
                chat.L(item.Label) + " · " + chat.L("git.hint." + item.Hint);
            void Run(GitChoice choice)
            {
                if (chat.ViewOnly || chat.gitStatus?["status"] is not { } state || !choice.Enabled) return;
                var current = GitActions(state);
                if (current.Primary != choice && !current.Menu.Contains(choice)) return;
                if (chat.conversationScope is not { IsDisposed: false } lifetime) return;
                lifetime.Run(() =>
                {
                    if (choice.Action is "Commit" or "CommitPush") _ = chat.OpenGitCommitDialog(choice.Action);
                    else _ = chat.GitAction(choice.Action);
                });
            }
            string icon = action.Action switch { "Push" or "PublishBranch" => "upload", "Pull" => "download", _ => "git-branch" };
            return Segments(icon, chat.L(action.Label), labels, action.Enabled, () => Run(action),
                actions.Menu.Select(item => MenuFlyoutItem(Explain(item), WindowMenuAnchor.Action(chat.window, () => Run(item)),
                    isEnabled: () => item.Enabled)).ToArray(), Explain(action)).TestId("git-controls");
        }

        private Node Segments(string icon, string title, bool labels, bool enabled, Action run, MenuEntry[] alternatives,
            string? description = null)
        {
            var primary = Row(Design.Icon(icon, 14)).AlignItems(Align.Center).Justify(Justify.Center)
                .Padding(labels ? 10 : 5, 0).Height(24).Gap(4).Role(SemanticRole.Button)
                .AccessibleName(description ?? title).ToolTip(description ?? title).Clickable(run).Enabled(enabled).Hover(s => s.Background(Design.Hover));
            if (description != null) primary.TestId("git-quick-action");
            if (labels) primary.Add(Text(title).MaxLines(1).FontSize(14));
            return Row(primary, Stack().Width(1).Height(16).Background(Design.Border),
                HeaderMenu(Design.IconButton("chevron-down", title, () => { }, 12, 24), alternatives))
                .Padding(1, 0).AlignItems(Align.Center).Height(26).Border(1, Design.Border).CornerRadius(10);
        }
    }
}

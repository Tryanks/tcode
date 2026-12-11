using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    // Each split pane has its own breakpoints. Measure the pane rather than the window.
    private sealed class ChatHeader(Workspace chat, Workspace owner, Pane slot, List<MenuEntry> paneMenu) : Component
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

        private HeaderMenuLayout? webMenu;
        private MenuEntry[] webEntries = [];

        // Fuju draws browser popups in a separate frame host. A breakpoint replaces the
        // visible header buttons, so keep the open menu's real anchor in the header layout.
        private sealed class HeaderMenuLayout : Layout
        {
            private readonly Node anchor;
            private Point point;

            internal HeaderMenuLayout(Node content, Node anchor)
            {
                this.anchor = anchor;
                AddChild(content);
                AddChild(anchor);
            }

            internal void Open(Node button)
            {
                var from = button.BoundsInWindow;
                var here = BoundsInWindow;
                point = new Point(from.X - here.X, from.Bottom - here.Y);
                anchor.SetPosition(point);
                MenuBehaviour.Of(anchor)!.Open();
            }

            protected override Size Arrange(LayoutChildren children, Constraints constraints)
            {
                var size = children[0].Measure(constraints);
                children[0].Place(0, 0);
                children[1].Measure(Constraints.Tight(new Size(1, 1)));
                children[1].Place(point.X, point.Y);
                return size;
            }
        }

        private Node HeaderMenu(Node button, MenuEntry[] entries)
        {
            if (!OperatingSystem.IsBrowser()) return button.MenuFlyout(entries);
            return button.Semantics(s => s.HasPopup(PopupKind.Menu)).Clickable(() =>
            {
                webEntries = entries;
                webMenu?.Open(button);
            });
        }

        protected override Node Build()
        {
            var bar = Dynamic(() =>
            {
                _ = owner.IndexRevision;
                _ = chat.Revision;
                _ = chat.ToolRevision;
                var state = chat.SessionStatus;
                bool draft = (bool?)state?["draft"] == true;
                string title = draft ? chat.L("chat.new_thread") : (string?)state?["title"] ?? (string?)chat.SessionMeta?["title"] ?? chat.L("chat.no_active_thread");
                var projectId = (string?)state?["project_id"] ?? (string?)chat.SessionMeta?["project_id"];
                var project = projectId != null ? chat.Common.Projects.GetValueOrDefault(projectId) : null;
                return Design.Compact ? Compact(title, project) : Desktop(title, draft, project);
            }).Height(52).AlignSelf(Align.Stretch);
            if (!OperatingSystem.IsBrowser()) return bar;
            var anchor = Spacer().MenuFlyout(() => webEntries);
            return webMenu = new HeaderMenuLayout(bar, anchor).Height(52).AlignSelf(Align.Stretch);
        }

        private Node Compact(string title, JsonNode? project)
        {
            var back = Design.IconButton("chevron-left", chat.L("mobile.threads"), () => owner.Page = "threads", 20, 36);
            var tools = Design.IconButton("panel-right", chat.L("chat.panels"), chat.OpenCompactPanels, 18, 36);
            var heading = Column(Text(title).FontSize(16).FontWeight(500).MaxLines(1)).AlignItems(Align.Center);
            if ((string?)project?["name"] is { } projectName)
                heading.Add(Text(projectName).FontSize(12).Foreground(Design.Muted).MaxLines(1));
            return Row(Row(back).Grow(), heading,
                Row(Design.IconButton("search", chat.L("palette.actions"), owner.OpenPalette, 18, 36), tools)
                    .Grow().Justify(Justify.End)).Padding(8, 0).AlignItems(Align.Center).Height(52);
        }

        private IEnumerable<(string Mode, string Icon, string Key)> Tools()
        {
            if (chat.ToolAllowed("terminals")) yield return ("terminal", "panel-bottom", "chat.toggle_terminal");
            yield return ("tasks", "map", "chat.toggle_tasks");
            if (ToolItems(chat.SessionStatus?["native_subagents"]).Any() ||
                owner.Common.Sessions.Values.Any(s => (string?)s["parent_session_id"] == chat.SessionId))
                yield return ("agents", "users", "agents.toggle");
            if (chat.PreviewEnabled && chat.ToolAllowed("preview")) yield return ("preview", "globe", "chat.toggle_preview");
            yield return ("diff", "panel-right", "chat.toggle_diff");
            if (ToolItems(chat.SessionMeta?["pull_requests"]).Any())
                yield return ("pull_requests", "git-pull-request", "pull_requests.toggle");
        }

        private IEnumerable<MenuEntry> ToolMenu() => Tools().Select(tool =>
            MenuFlyoutItem(chat.L(tool.Key), () => chat.OpenTool(tool.Mode)));

        private Node Desktop(string title, bool draft, JsonNode? project)
        {
            bool session = chat.SessionId.Length > 0;
            float caption = OperatingSystem.IsWindows() && !chat.SideDockOpen ? 138 : 0;
            float inset = owner.SidebarCollapsed && slot == owner.PaneList.First() ? Design.TrafficInset : 0;
            float width = measuredWidth.Value - caption - inset;
            bool overflow = width > 0 && width < 490;
            bool labels = width >= 730;
            var bar = Row().Height(52).Padding(Math.Max(8, inset), 0, caption > 0 ? 0 : 8, 0).Gap(4)
                .AlignItems(Align.Center);
            bar.Add(Design.IconButton(owner.SidebarCollapsed ? "panel-left-open" : "panel-left",
                chat.L(owner.SidebarCollapsed ? "sidebar.expand" : "sidebar.collapse"), owner.ToggleSidebar, 14, 24));
            var path = Row().Gap(6).AlignItems(Align.Center).MinWidth(0).Grow().Clip().WindowDrag();
            if ((string?)chat.SessionMeta?["parent_session_id"] is { } parent)
                path.Add(Design.IconButton("corner-left-up", (string?)chat.ThreadMeta(parent)?["title"] ?? chat.L("preview.back"),
                    () => chat.SelectSession(parent), 14, 24));
            if ((string?)project?["name"] is { } name)
            {
                path.Add(chat.ProjectArtwork(project, 16));
                path.Add(Text((bool?)project["quick_chat"] == true ? chat.L("sidebar.quick_chat") : name).FontSize(16).MaxLines(1).MaxWidth(200));
                path.Add(Text("/").FontSize(16).Foreground(Design.Muted));
            }
            var label = Text(title).MaxLines(1).FontSize(16).FontWeight(500)
                .Foreground(draft || !session ? Design.Muted : Design.Ink).MinWidth(0);
            if (session)
                label.ContextMenu(chat.ThreadManagementActions(chat.SessionId).ToArray());
            path.Add(label);
            bar.Add(path);

            if (session && !chat.ViewOnly && chat.gitStatus?["status"] is { } status)
                bar.Add(Git(status, labels));
            var menu = Design.IconButton(overflow ? "ellipsis" : "columns-2",
                chat.L(overflow ? "chat.header_more" : "panes.menu"), () => { }, 14, 24)
                .TestId("pane-menu-" + slot.Id);
            if (session && !overflow)
            {
                if (chat.CanOpenEditor)
                {
                    var entry = MenuFlyoutItem(chat.L("chat.open_zed"), () => _ = chat.OpenEditor());
                    bar.Add(Segments("external-link", chat.L("chat.open"), labels, true,
                        () => _ = chat.OpenEditor(), [entry]));
                }
                foreach (var tool in Tools())
                {
                    var control = Design.IconButton(tool.Icon, chat.L(tool.Key), () => chat.OpenTool(tool.Mode), 14, 24);
                    if (chat.IsToolOpen(tool.Mode)) control.Background(Design.Active);
                    if (tool.Mode == "terminal") control.TestId("toggle-terminal-dock");
                    if (tool.Mode == "diff") control.TestId("open-tools-dock");
                    bar.Add(control);
                }
            }
            var entries = overflow && session ? ToolMenu().Concat(paneMenu).ToArray() : paneMenu.ToArray();
            slot.FocusTarget = menu;
            // A single empty pane has no actions in the original strip.
            if (session || owner.PaneList.Count() > 1) bar.Add(HeaderMenu(menu, entries));
            if (owner.PaneList.Count() > 1)
                bar.Add(Design.IconButton("close", chat.L("panes.close"), () =>
                {
                    owner.ActivePaneId = slot.Id;
                    owner.CloseActivePane(false);
                }, 14, 24));
            if (caption > 0 && slot == owner.PaneList.Last()) bar.Add(Design.Caption());
            return bar;
        }

        private Node Git(JsonNode status, bool labels)
        {
            bool repo = ToolBool(status, "is_repo"), busy = ToolBool(chat.gitStatus, "busy");
            bool dirty = ToolBool(status, "has_working_tree_changes"), detached = ToolBool(status, "detached");
            bool upstream = ToolBool(status, "has_upstream"), remote = chat.ToolAllowed("git_remote");
            int ahead = (int?)status["ahead"] ?? 0, behind = (int?)status["behind"] ?? 0;
            bool publish = !upstream && ToolBool(status, "has_origin_remote") && status["branch"] != null;
            bool enabled = !busy && !detached;
            var options = new List<(string Id, string Label, bool Enabled)>();
            if (!repo) options.Add(("InitializeGit", "init", !busy));
            else
            {
                options.Add(("Commit", "commit", enabled && dirty));
                if (remote)
                {
                    options.Add(("CommitPush", "commit_push", enabled && dirty && upstream));
                    options.Add(("Push", "push", enabled && upstream && ahead > 0 && behind == 0));
                    if (upstream) options.Add(("Pull", "pull", enabled && behind > 0 && ahead == 0));
                    else if (publish) options.Add(("PublishBranch", "publish", enabled));
                }
            }
            string quick = !repo ? "InitializeGit" : busy || detached ? "Commit" :
                dirty ? (remote && upstream && ToolBool(status, "has_commits") ? "CommitPush" : "Commit") :
                remote && publish ? "PublishBranch" : remote && upstream && behind > 0 ? "Pull" :
                remote && upstream && ahead > 0 ? "Push" : "Commit";
            var action = options.First(item => item.Id == quick);
            void Run(string id)
            {
                if (id is "Commit" or "CommitPush") _ = chat.OpenGitCommitDialog(id);
                else _ = chat.GitAction(id);
            }
            string icon = quick switch { "Push" or "PublishBranch" => "upload", "Pull" => "download", _ => "git-branch" };
            return Segments(icon, chat.L("git.action." + action.Label), labels, action.Enabled, () => Run(quick),
                options.Select(item => MenuFlyoutItem(chat.L("git.action." + item.Label), () => Run(item.Id),
                    isEnabled: () => item.Enabled)).ToArray());
        }

        private Node Segments(string icon, string title, bool labels, bool enabled, Action run, MenuEntry[] alternatives)
        {
            var primary = Row(Design.Icon(icon, 14)).AlignItems(Align.Center).Justify(Justify.Center)
                .Padding(labels ? 8 : 5, 0).Height(24).Gap(4).Role(SemanticRole.Button)
                .AccessibleName(title).ToolTip(title).Clickable(run).Enabled(enabled).Hover(s => s.Background(Design.Hover));
            if (labels) primary.Add(Text(title).MaxLines(1).FontSize(14));
            return Row(primary, Stack().Width(1).Height(14).Background(Design.Border),
                HeaderMenu(Design.IconButton("chevron-down", title, () => { }, 12, 24), alternatives))
                .AlignItems(Align.Center).Height(26).Border(1, Design.Border).CornerRadius(10);
        }
    }
}

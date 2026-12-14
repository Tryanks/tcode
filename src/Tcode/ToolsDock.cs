using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial bool TerminalDockOpen { get; set; }
    [State] private partial bool SideDockOpen { get; set; }
    [State] private partial bool DockExpanded { get; set; }
    [State] private partial int SideTool { get; set; } = (int)ToolPage.Changes;

    private static ToolPage ToolMode(string mode) => mode switch
    {
        "diff" => ToolPage.Changes,
        "tasks" or "plan" => ToolPage.Tasks,
        "agents" => ToolPage.Agents,
        "pull_requests" => ToolPage.PullRequests,
        "preview" => ToolPage.Preview,
        _ => ToolPage.Terminal,
    };

    internal bool IsToolOpen(string mode) => Page == "tools" && (ToolMode(mode) == ToolPage.Terminal
        ? TerminalDockOpen : SideDockOpen && (ToolPage)SideTool == ToolMode(mode));

    private string? pendingTerminalOpen;

    private void StartRequestedTerminal()
    {
        if (pendingTerminalOpen == null || SessionStatus is not { } status) return;
        string requested = pendingTerminalOpen;
        pendingTerminalOpen = null;
        if (requested == SessionId && TerminalDockOpen && !ViewOnly && ToolAllowed("terminals") &&
            !ToolBool(status, "terminal_open"))
            Command("toggle_terminal_panel", ToolSession(SessionId));
    }

    internal void OpenTool(string mode)
    {
        var tool = ToolMode(mode);
        if (Design.CompactFor(window))
        {
            SideDockOpen = tool != ToolPage.Terminal;
            TerminalDockOpen = tool == ToolPage.Terminal;
        }
        else if (IsToolOpen(mode)) { CloseTool(tool == ToolPage.Terminal); return; }
        if (tool == ToolPage.Terminal)
        {
            TerminalDockOpen = true;
            pendingTerminalOpen = SessionId;
            StartRequestedTerminal();
        }
        else
        {
            SideDockOpen = true;
            SideTool = (int)tool;
        }
        SelectedTool = (int)tool;
        SaveToolMode(tool);
        SetToolScreen("tools");
    }

    private void CloseTool(bool terminal = false)
    {
        if (terminal)
        {
            pendingTerminalOpen = null;
            TerminalDockOpen = false;
            if (!ViewOnly && SessionId.Length > 0) Command("close_terminal_panel", ToolSession(SessionId));
        }
        else { SideDockOpen = false; DockExpanded = false; }
        if (SideDockOpen) SelectedTool = SideTool;
        else if (TerminalDockOpen) SelectedTool = (int)ToolPage.Terminal;
        else SetToolScreen("chat");
    }

    private void SetToolScreen(string screen)
    {
        var slot = paneSlot ?? PaneList.FirstOrDefault(p => p.Id == 0);
        if (screen != "tools") pendingTerminalOpen = null;
        if (slot != null) slot.Screen = screen;
        Page = screen;
        SaveDeviceNavigation(SessionId, screen);
    }

    private void SelectTool(ToolPage page)
    {
        SelectedTool = SideTool = (int)page;
        SideDockOpen = true;
        SaveToolMode(page);
    }

    private static void SaveToolMode(ToolPage tool) => DevicePreferences.Save(tool switch
    {
        ToolPage.Changes => "diff", ToolPage.Tasks => "plan", ToolPage.Agents => "agents",
        ToolPage.PullRequests => "pull_requests", ToolPage.Preview => "preview", _ => "terminal",
    }, "navigation", "panel");

    private Node ToolDock(Func<Node>? header = null)
    {
        if (!SideDockOpen && !TerminalDockOpen)
        {
            var tool = ToolMode(DevicePreferences.Read("navigation", "panel")?.ToString() ?? "terminal");
            if (tool == ToolPage.Preview && !PreviewEnabled) tool = ToolPage.Changes;
            SelectedTool = (int)tool;
            if (tool == ToolPage.Terminal) TerminalDockOpen = true;
            else { SideTool = (int)tool; SideDockOpen = true; }
        }
        return new ConversationTools(this, header).AlignSelf(Align.Stretch).Grow();
    }

    private sealed class ConversationTools(Workspace owner, Func<Node>? header) : Component
    {
        // GPUI reserves 300 px for the overflowing chat header, 28 for the pane
        // close control, and at least 320 for the drawer before docking on Web.
        private const int WebChatMinWidth = 328;
        private const int WebPanelMinWidth = 320;
        private readonly Signal<float> rightWidth = new((int?)DevicePreferences.Read("right_panel_width") ?? 560);
        private readonly Signal<float> terminalHeight = new(0);
        private readonly Signal<Size> extent = new(default);
        private readonly Signal<bool> wide = new(false);
        private Size measured;
        private bool scheduled;
        private int pendingResize;

        protected override Node Build()
        {
            owner.toolsMounted = true;
            owner.ConnectTools(owner.SessionId);
            Unmounted.Register(() => { owner.toolsMounted = false; owner.DisconnectTools(); });
            return Show(() => Design.Compact, owner.CompactPanels, () => Show(() => wide.Value || owner.TerminalDockOpen && !owner.SideDockOpen,
                () => Show(() => owner.SideDockOpen,
                    () => Show(() => owner.DockExpanded, owner.CoveringSidePanel,
                        () => Split(false, ChatWithTerminal(), owner.SideToolPanel())).Grow(), ChatWithTerminal).Grow(),
                () => Show(() => owner.SelectedTool == (int)ToolPage.Terminal,
                    owner.TerminalView, owner.CoveringSidePanel).Grow()).Grow()).Grow();
        }

        private Node Chat()
        {
            var body = Column().AlignItems(Align.Stretch).Grow();
            if (header != null) body.Add(header());
            body.Add(owner.ConversationWithToolRail());
            return body;
        }

        private Node ChatWithTerminal() => Show(() => owner.TerminalDockOpen,
            () => Split(true, Chat(), owner.TerminalView()), Chat).Grow();

        private Node Split(bool terminal, Node start, Node end)
        {
            float SavedHeight()
            {
                if (terminalHeight.Value > 0) return terminalHeight.Value;
                _ = owner.Revision;
                return (float?)owner.SessionStatus?["terminal_height"] is > 0 and var height ? height : 245;
            }
            float Position() => terminal ? extent.Value.Height - 1 - SavedHeight() : extent.Value.Width - 1 - rightWidth.Value;
            void Moved(float position)
            {
                if (terminal) terminalHeight.Value = Math.Max(0, extent.Value.Height - 1 - position);
                else rightWidth.Value = Math.Max(0, extent.Value.Width - 1 - position);
                _ = SaveSize(terminal, ++pendingResize, owner.SessionId);
            }
            // SplitPanel assigns bounds to its direct layout children. Keep a concrete root
            // around reactive fragments so they receive the pane bounds after switching.
            return SplitPanel(Column(start.Grow()).AlignItems(Align.Stretch), Column(end.Grow()).AlignItems(Align.Stretch), terminal ? Orientation.Vertical : Orientation.Horizontal,
                terminal ? 160 : OperatingSystem.IsBrowser() ? WebChatMinWidth - 1 : 200,
                terminal ? 110 : OperatingSystem.IsBrowser() ? WebPanelMinWidth : 280, Position, Moved)
                .TestId(terminal ? "conversation-terminal-dock" : "conversation-side-dock").Grow();
        }

        private async Task SaveSize(bool terminal, int change, string session)
        {
            try { await Task.Delay(140, Unmounted); }
            catch (OperationCanceledException) { return; }
            owner.window.Post(() =>
            {
                if (!IsMounted || pendingResize != change || session != owner.SessionId) return;
                if (!terminal) DevicePreferences.Save((int)Math.Round(rightWidth.Value), "right_panel_width");
                else if (!owner.ViewOnly && session.Length > 0)
                    owner.Command("set_terminal_height", new() { ["session_id"] = session, ["height"] = terminalHeight.Value });
            });
        }

        protected override Size MeasureContent(LayoutPass pass, in Constraints constraints, in Edges padding)
        {
            var size = base.MeasureContent(pass, constraints, padding);
            if (size.Width <= 0 || size.Height <= 0 || measured == size || WindowHost is not { } host) return size;
            measured = size;
            if (!scheduled)
            {
                scheduled = true;
                host.AppWindow.Post(() =>
                {
                    scheduled = false;
                    if (!IsMounted) return;
                    extent.Value = measured;
                    wide.Value = measured.Width >= (OperatingSystem.IsBrowser() ? WebChatMinWidth + WebPanelMinWidth : 480);
                });
            }
            return size;
        }
    }
}

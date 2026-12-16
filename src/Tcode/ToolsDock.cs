using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class ThreadPanels
    {
        internal readonly Signal<bool> Terminal = new(false);
        internal readonly Signal<bool> Side = new(false);
        internal readonly Signal<bool> Expanded = new(false);
        internal readonly Signal<ToolPage> Tab = new(ToolPage.Changes);
        internal readonly Signal<ToolPage> Selected = new(ToolPage.Terminal);
    }

    private readonly Dictionary<string, ThreadPanels> panels = [];
    private ThreadPanels Panels
    {
        get
        {
            var saved = (paneOwner ?? this).panels;
            if (!saved.TryGetValue(SessionId, out var state)) saved[SessionId] = state = new();
            return state;
        }
    }

    private bool TerminalDockOpen { get => Panels.Terminal.Value; set => Panels.Terminal.Value = value; }
    private bool SideDockOpen { get => Panels.Side.Value; set => Panels.Side.Value = value; }
    private bool DockExpanded { get => Panels.Expanded.Value; set => Panels.Expanded.Value = value; }
    private ToolPage SideTool { get => Panels.Tab.Value; set => Panels.Tab.Value = value; }
    private ToolPage SelectedTool { get => Panels.Selected.Value; set => Panels.Selected.Value = value; }
    private bool HasOpenTools => SideDockOpen || TerminalDockOpen;
    private ConversationTools? mountedDock;

    private bool KeyboardPane
    {
        get
        {
            var owner = paneOwner ?? this;
            return owner.ActivePane.Id == (paneSlot?.Id ?? 0) &&
                (owner.GroupWindow == null || owner.GroupWindow.Selected == owner.HostId) && owner.HostIsVisible;
        }
    }

    private void FocusUncoveredConversation()
    {
        var thread = SessionId;
        window.Post(() =>
        {
            if (!IsMounted || SessionId != thread || Design.CompactFor(window) || !KeyboardPane || ViewOnly ||
                MainPage is not ("chat" or "tools") || mountedDock?.CoversChat == true ||
                window.FocusedNode is TextEditorNode or TerminalViewport) return;
            if (messageDrafts.TryGetValue((HostId, thread), out var draft) && draft.Editor is { IsMounted: true } editor)
                editor.Focus();
        });
    }

    private bool BackFromTools()
    {
        if (Design.CompactFor(window))
        {
            if (selectedPrKey != null) ClearPullRequests();
            else SetToolScreen("chat");
            return true;
        }
        if (mountedDock?.CoversChat != true) return false;
        CloseTool();
        return true;
    }

    private static ToolPage ToolMode(string mode) => mode switch
    {
        "diff" => ToolPage.Changes,
        "tasks" or "plan" => ToolPage.Tasks,
        "agents" => ToolPage.Agents,
        "pull_requests" => ToolPage.PullRequests,
        "preview" => ToolPage.Preview,
        _ => ToolPage.Terminal,
    };

    internal bool IsToolOpen(string mode) => ToolMode(mode) == ToolPage.Terminal
        ? TerminalDockOpen : SideDockOpen && SideTool == ToolMode(mode);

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

    private void ToggleTool(string mode)
    {
        if (!Design.CompactFor(window) && IsToolOpen(mode)) CloseTool(ToolMode(mode) == ToolPage.Terminal);
        else OpenTool(mode);
    }

    internal void OpenTool(string mode)
    {
        var tool = ToolMode(mode);
        if (Design.CompactFor(window))
        {
            SideDockOpen = tool != ToolPage.Terminal;
            TerminalDockOpen = tool == ToolPage.Terminal;
        }
        else if (IsToolOpen(mode)) return;
        if (tool == ToolPage.Terminal)
        {
            TerminalDockOpen = true;
            pendingTerminalOpen = SessionId;
            StartRequestedTerminal();
        }
        else
        {
            SideDockOpen = true;
            SideTool = tool;
        }
        SelectedTool = tool;
        SaveToolMode(tool);
        SetToolScreen("tools");
        if (tool != ToolPage.Terminal) FocusUncoveredConversation();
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
        else if (TerminalDockOpen) SelectedTool = ToolPage.Terminal;
        else SetToolScreen("chat");
        if (!TerminalDockOpen) FocusUncoveredConversation();
    }

    private void SetToolScreen(string screen)
    {
        if (screen != "tools")
        {
            pendingTerminalOpen = null;
            TerminalDockOpen = SideDockOpen = DockExpanded = false;
        }
        Page = SessionId.Length > 0 && !Design.CompactFor(window) ? "chat" : screen;
        SaveDeviceNavigation(SessionId, screen);
    }

    private void SelectTool(ToolPage page)
    {
        SelectedTool = SideTool = page;
        SideDockOpen = true;
        SaveToolMode(page);
    }

    private static void SaveToolMode(ToolPage tool) => SaveNavigation(tool switch
    {
        ToolPage.Changes => "diff", ToolPage.Tasks => "plan", ToolPage.Agents => "agents",
        ToolPage.PullRequests => "pull_requests", ToolPage.Preview => "preview", _ => "terminal",
    }, "panel");

    private Node ToolDock(Func<Node> header) =>
        new ConversationTools(this, header).AlignSelf(Align.Stretch).Grow();

    private sealed class ConversationTools(Workspace owner, Func<Node> header) : Component
    {
        private static readonly WindowExtensionSlot<Signal<float>> PanelWidth = new();
        private const int ChatMinimum = 328;
        private static int PanelMinimum => 320 + Design.CaptionWidth;
        private Signal<float> rightWidth = null!;
        private readonly Signal<float> terminalHeight = new(0);
        private readonly Signal<Size> extent = new(default);
        private readonly Signal<bool> wide = new(true);
        private Size measured;
        private bool scheduled;
        private int widthRevision, heightRevision;

        internal bool CoversChat => owner.SideDockOpen && (owner.DockExpanded || !wide.Value);
        internal float SideWidth => CoversChat ? extent.Value.Width :
            Math.Min(rightWidth.Value, extent.Value.Width - ChatMinimum - 1);
        internal bool WouldCoverAfterSplit => owner.SideDockOpen && (owner.DockExpanded ||
            measured.Width / 2 < ChatMinimum + PanelMinimum);

        protected override Node Build()
        {
            rightWidth = WindowHost!.GetOrCreateExtension(PanelWidth,
                () => new Signal<float>((int?)DevicePreferences.Read("right_panel_width") ?? 560));
            owner.toolsMounted = true;
            owner.mountedDock = this;
            owner.ConnectTools(owner.SessionId);
            Unmounted.Register(() =>
            {
                if (owner.mountedDock != this) return;
                owner.mountedDock = null;
                owner.toolsMounted = false;
                owner.DisconnectTools();
            });
            return Show(() => Design.Compact, owner.CompactPanels, () =>
                Show(() => owner.SideDockOpen, () =>
                    Show(() => CoversChat,
                        () => Show(() => !wide.Value && owner.SelectedTool == ToolPage.Terminal,
                            owner.TerminalView, Cover).Grow(),
                        () => Split(false, ChatWithTerminal(), owner.SideToolPanel())).Grow(), ChatWithTerminal).Grow()).Grow();
        }

        private Node Cover()
        {
            var panel = owner.CoveringSidePanel().Focusable().TabStop(false);
            owner.window.Post(() =>
            {
                if (panel.IsMounted && owner.KeyboardPane && owner.window.FocusedNode == null) panel.Focus();
            });
            return panel;
        }

        private Node Chat()
        {
            var body = Column().AlignItems(Align.Stretch).Grow();
            body.Add(header());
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
                _ = SaveSize(terminal, terminal ? ++heightRevision : ++widthRevision, owner.SessionId);
            }
            return SplitPanel(Column(start.Grow()).AlignItems(Align.Stretch), Column(end.Grow()).AlignItems(Align.Stretch), terminal ? Orientation.Vertical : Orientation.Horizontal,
                terminal ? 160 : ChatMinimum - 1,
                terminal ? 110 : PanelMinimum, Position, Moved)
                .TestId(terminal ? "conversation-terminal-dock" : "conversation-side-dock").Grow();
        }

        private async Task SaveSize(bool terminal, int change, string session)
        {
            try { await Task.Delay(140, Unmounted); }
            catch (OperationCanceledException) { return; }
            owner.window.Post(() =>
            {
                if (!IsMounted || (terminal ? heightRevision : widthRevision) != change || session != owner.SessionId) return;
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
                    bool covered = CoversChat;
                    wide.Value = measured.Width >= ChatMinimum + PanelMinimum;
                    if (covered && !CoversChat) owner.FocusUncoveredConversation();
                });
            }
            return size;
        }
    }
}

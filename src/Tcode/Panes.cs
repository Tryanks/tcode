using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using Fuju.Input;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private abstract record PaneLayout;
    private sealed record Pane(int Id, Replica Thread) : PaneLayout
    {
        public Workspace? View { get; set; }
        public TranscriptHit? PendingEntry { get; set; }
        public Node? Surface { get; set; }
        public Node? FocusTarget { get; set; }
        public List<string> History { get; } = [];
        public int Cursor { get; set; } = -1;
    }
    private sealed record Split(PaneLayout First, PaneLayout Second, bool Vertical) : PaneLayout
    {
        public Signal<float> Position { get; init; } = new(float.NaN);
    }

    private readonly Workspace? paneOwner;
    private readonly Pane? paneSlot;
    private PaneLayout? layout;
    private int nextPaneId;
    [State] private partial int PaneRevision { get; set; }
    [State] private partial int ActivePaneId { get; set; }
    [State] private partial bool PaneZoom { get; set; }

    private void OpenMachineChooser() => showMachines();

    private Workspace(Workspace owner, Pane slot) : this(owner.HostId, owner.OpenMachineChooser)
    {
        paneOwner = owner;
        paneSlot = slot;
        replica = slot.Thread;
        messageDrafts = owner.messageDrafts;
        locale = owner.locale;
        language = owner.language;
        initialSelectionStarted = true;
    }

    private PaneLayout LayoutTree => layout ??= new Pane(0, replica) { View = this };
    private IEnumerable<Pane> PaneList => Leaves(LayoutTree);
    private Pane ActivePane => PaneList.FirstOrDefault(p => p.Id == ActivePaneId) ?? PaneList.First();

    private static IEnumerable<Pane> Leaves(PaneLayout tree) => tree is Pane leaf
        ? [leaf] : Leaves(((Split)tree).First).Concat(Leaves(((Split)tree).Second));

    private static PaneLayout? ChangePane(PaneLayout tree, Pane leaf, PaneLayout? replacement)
    {
        if (ReferenceEquals(tree, leaf)) return replacement;
        if (tree is not Split branch) return tree;
        var left = ChangePane(branch.First, leaf, replacement);
        var right = ChangePane(branch.Second, leaf, replacement);
        if (left == null) return right;
        if (right == null) return left;
        return ReferenceEquals(left, branch.First) && ReferenceEquals(right, branch.Second)
            ? branch : branch with { First = left, Second = right };
    }

    private const float SplitPaneWidth = 300 + 28;
    private const float SingleColumnWidth = 490;
    private static readonly Pane WaitingPane = new(-1, new Replica());

    internal int PanelCount { get { _ = PaneRevision; return PaneList.Count(); } }
    internal float MinimumTileWidth { get { _ = PaneRevision; _ = IndexRevision; return PaneWidth(LayoutTree, SplitPaneWidth, null); } }
    [State] private partial float? TileWidth { get; set; }
    [State] private partial int TileBudget { get; set; } = 6;
    [State] private partial bool TileZoom { get; set; }
    [State] private partial bool TileTopLeft { get; set; } = true;
    [State] private partial bool TileTopRight { get; set; } = true;
    private bool SharedArea => TileWidth != null;
    private bool MultiplePanes => PaneList.Skip(1).Any() || SharedArea;
    private bool Zoomed => PaneZoom || TileZoom;

    private void ToggleZoom()
    {
        if (SharedArea) GroupWindow!.ToggleClientZoom(this);
        if (PaneList.Skip(1).Any()) PaneZoom = !PaneZoom;
    }

    private float PaneWidth(PaneLayout tree, float floor, string? incoming)
    {
        float Width(PaneLayout node, bool leftEdge)
        {
            if (node is Split split)
            {
                float first = Width(split.First, leftEdge);
                float second = Width(split.Second, false);
                return split.Vertical ? Math.Max(first, second) : first + second;
            }
            var id = ReferenceEquals(node, WaitingPane) && incoming != null ? incoming : ((Pane)node).Thread.SessionId;
            var thread = id.Length == 0 ? null : ThreadMeta(id);
            bool parentLink = thread?["remote_parent"] != null ||
                ((string?)thread?["parent_session_id"] is { } parent && ThreadMeta(parent) != null);
            return floor + (parentLink ? 28 : 0) + (leftEdge && SidebarCollapsed ? Design.TrafficInset : 0);
        }
        return Width(tree, true);
    }

    private bool FitsPaneLayout(PaneLayout tree, string? incoming = null)
    {
        if (Design.CompactFor(window) || Leaves(tree).Count() > TileBudget) return false;
        if (TileWidth is { } assigned)
            return PaneWidth(tree, SplitPaneWidth, incoming) <= assigned;
        float sidebar = SidebarCollapsed ? 0 : sidebarWidth.Value;
        return Math.Max(SingleColumnWidth, PaneWidth(tree, tree is Pane ? SingleColumnWidth : SplitPaneWidth, incoming)) <=
            window.Size.Width - sidebar;
    }

    private bool CanSplitPane(Pane from, bool vertical) => PaneList.Count() < 6 &&
        FitsPaneLayout(ChangePane(LayoutTree, from, new Split(from, WaitingPane, vertical))!);

    private bool SplitActivePane(bool vertical, bool createDraft = true)
    {
        var from = ActivePane;
        if (!CanSplitPane(from, vertical)) return false;
        var into = new Pane(++nextPaneId, new Replica());
        layout = ChangePane(LayoutTree, from, new Split(from, into, vertical));
        ActivePaneId = into.Id;
        PaneZoom = false;
        Page = "chat";
        PaneRevision++;
        if (createDraft && !ViewOnly && !(from.Thread.Status?["draft"]?.GetValue<bool>() == true &&
            string.IsNullOrEmpty((string?)ThreadMeta(from.Thread.SessionId)?["draft_text"])))
            RunInConversation(() => CreatePaneDraft(from, into));
        return true;
    }

    private async Task CreatePaneDraft(Pane from, Pane into)
    {
        var id = (string?)from.Thread.Status?["project_id"] ?? (string?)ThreadMeta(from.Thread.SessionId)?["project_id"];
        var project = id != null ? Common.Projects.GetValueOrDefault(id) : null;
        var response = project == null || (bool?)project["quick_chat"] == true
            ? await StartDraft()
            : await StartDraft(id, (string?)project["root"]);
        if (!PaneList.Contains(into) || into.Thread.SessionId.Length > 0 || response?["type"]?.ToString() != "session_id" ||
            (string?)response["content"] is not { } created) return;
        if (ActivePaneId == into.Id) SelectPaneSession(created, into, newlyCreated: true);
        else SetThread(into, created, newlyCreated: true);
    }

    private void FocusNextPane(int direction)
    {
        var panes = PaneList.ToArray();
        int next = Array.IndexOf(panes, ActivePane) + direction;
        var host = this;
        if ((uint)next >= panes.Length && GroupWindow?.NextClient(this, direction) is { } neighbor)
        {
            host = neighbor;
            panes = host.PaneList.ToArray();
            next = direction > 0 ? 0 : panes.Length - 1;
        }
        var active = panes[(next + panes.Length) % panes.Length];
        host.ActivePaneId = active.Id;
        host.Page = "chat";
        window.Post(() => active.FocusTarget?.Focus());
    }

    private void SelectPaneSession(string session, Pane target, bool newlyCreated = false)
    {
        navigationVersion++;
        var existing = session.Length == 0 ? null : PaneList.FirstOrDefault(p => p.Thread.SessionId == session);
        var slot = existing ?? target;
        ActivePaneId = slot.Id;
        Page = "chat";
        SaveDeviceNavigation(session, "chat");
        if (session.Length > 0 && (slot.Cursor < 0 || slot.History[slot.Cursor] != session))
        {
            if (slot.Cursor + 1 < slot.History.Count) slot.History.RemoveRange(slot.Cursor + 1, slot.History.Count - slot.Cursor - 1);
            slot.History.Add(session);
            slot.Cursor = slot.History.Count - 1;
        }
        SetThread(slot, session, newlyCreated);
        if (slot.Id == 0 && session.Length == 0) Page = "chat";
    }

    private void OpenBeside(string id)
    {
        if (PaneList.FirstOrDefault(p => p.Thread.SessionId == id) is { } existing)
        {
            SelectPaneSession(id, existing);
            return;
        }
        var origin = ActivePane.View;
        bool cover = origin?.mountedDock?.WouldCoverAfterSplit == true;
        if (!SplitActivePane(false, createDraft: false)) return;
        if (cover) origin!.CloseTool();
        SelectPaneSession(id, ActivePane);
    }

    private void CloseActivePane(bool others)
    {
        var active = ActivePane;
        if (SharedArea && (others || !PaneList.Skip(1).Any())) GroupWindow!.CloseClient(this, others);
        else if (TileZoom) GroupWindow!.ToggleClientZoom(this);
        if (layout == null || PaneList.Count() == 1) return;
        layout = others ? active : ChangePane(LayoutTree, active, null);
        if (!PaneList.Any(p => p.Id == 0) && SessionId.Length != 0) SelectThisPane("");
        ActivePaneId = others ? active.Id : PaneList.First().Id;
        PaneZoom = false;
        Page = "chat";
        PaneRevision++;
    }

    private void ResetPaneLayout()
    {
        if (SessionId.Length != 0) SelectThisPane("");
        layout = new Pane(0, replica) { View = this };
        historyAnchors.Clear();
        panels.Clear();
        ActivePaneId = 0;
        PaneZoom = false;
        PaneRevision++;
    }

    private long? PaneCursor(string? id)
    {
        if (id == null) return null;
        foreach (var pane in PaneList)
        {
            if (pane.Thread.SessionId == id) return pane.Thread.HistoryEnd;
            if (pane.View?.compactLeads.GetValueOrDefault(id) is { } lead) return lead.HistoryEnd;
        }
        return null;
    }

    private bool ObservesTerminal(JsonNode envelope) => envelope["topic"]?["content"] is JsonObject content &&
        (paneOwner ?? this).subscriptions.Contains(this, "terminal", content);

    private void DeliverPaneEvents(JsonNode envelope, bool threadEvent)
    {
        string? session = (string?)envelope["topic"]?["content"]?["session_id"];
        var topic = (string?)envelope["topic"]?["type"];
        var type = (string?)envelope["event"]?["type"];
        if (threadEvent && session != null && compactLeads.TryGetValue(session, out var held)) held.Accept(envelope);
        foreach (var slot in PaneList.Where(p => p.Id != 0))
        {
            if (type == "index_remove_session" && slot.Thread.SessionId == (string?)envelope["event"]?["content"]?["session_id"])
            {
                if (slot.View is { } mounted) mounted.SelectThisPane("");
                else slot.Thread.Select("");
                continue;
            }
            if (slot.View is not { } view) continue;
            if (threadEvent)
            {
                if (session != null && session != slot.Thread.SessionId)
                {
                    if (view.compactLeads.TryGetValue(session, out var lead)) lead.Accept(envelope);
                    continue;
                }
                if (topic == "terminal" && !view.ObservesTerminal(envelope)) continue;
                if (!slot.Thread.Accept(envelope)) continue;
            }
            view.OnToolsEvent(envelope);
            if (topic == "terminal") continue;
            view.OnConversationEvent(envelope);
            view.Refresh();
        }
    }

    private Node BuildChildPane()
    {
        var slot = paneSlot!;
        slot.View = this;
        SessionId = slot.Thread.SessionId;
        Page = "chat";
        if (slot.PendingEntry is { } entry && SessionId.Length > 0)
        {
            messageHit = entry;
            slot.PendingEntry = null;
        }
        if (SessionId.Length > 0)
            foreach (var topic in ThreadTopics) Subscribe(topic, SessionFields(SessionId));
        Unmounted.Register(() =>
        {
            foreach (var entry in paneOwner!.subscriptions.Watched(this)) Unsubscribe(entry.Type, entry.Content);
            if (ReferenceEquals(slot.View, this)) slot.View = null;
        });
        return PaneBody(slot);
    }

    private bool SinglePane()
    {
        _ = PaneRevision;
        return Design.Compact || PaneZoom || LayoutTree is Split && !FitsPaneLayout(LayoutTree);
    }

    private bool AtTopCorner(bool right)
    {
        var owner = paneOwner ?? this;
        if (!(right ? owner.TileTopRight : owner.TileTopLeft)) return false;
        var tree = owner.SinglePane() ? owner.ActivePane : owner.LayoutTree;
        while (tree is Split split) tree = right && !split.Vertical ? split.Second : split.First;
        return ((Pane)tree).Id == (paneSlot?.Id ?? 0);
    }

    private bool HasCaption => Design.CaptionWidth > 0 && AtTopCorner(right: true);
    private float WindowInset => Design.TrafficInset > 0 && (paneOwner ?? this).SidebarHidden && AtTopCorner(right: false)
        ? Design.TrafficInset : 0;

    private Node HostPanes()
    {
        Node Content(bool single) => Dynamic(() =>
        {
            _ = PaneRevision;
            return DrawPane(single ? ActivePane : LayoutTree);
        }).Grow();
        return Show(() => MainPage == "settled", () => Dynamic(ThreadBrowserView),
            () => Show(SinglePane, () => Content(true), () => Content(false)).Grow()).Grow();
    }

    private Node DrawPane(PaneLayout tree)
    {
        if (tree is Pane leaf) return leaf.Id == 0 ? PaneBody(leaf) : new Workspace(this, leaf).Grow();
        var split = (Split)tree;
        return SplitPanel(DrawPane(split.First), DrawPane(split.Second),
            split.Vertical ? Orientation.Vertical : Orientation.Horizontal, 100, 100,
            () => split.Position.Value, v => split.Position.Value = v).Grow();
    }

    private IEnumerable<(string Key, string Icon, Action Run)> AvailablePaneActions()
    {
        var count = PaneList.Count();
        if (CanSplitPane(ActivePane, false)) yield return ("panes.split_right", "columns-2", () => SplitActivePane(false));
        if (CanSplitPane(ActivePane, true)) yield return ("panes.split_down", "rows-2", () => SplitActivePane(true));
        if (count > 1 || SharedArea)
        {
            yield return ("panes.close", "close", () => CloseActivePane(false));
            yield return ("panes.close_others", "close", () => CloseActivePane(true));
            yield return (Zoomed ? "panes.unzoom" : "panes.zoom", Zoomed ? "minimize-2" : "maximize-2", ToggleZoom);
            if (!Zoomed)
            {
                foreach (var (side, key) in new[] { ("left", NamedKey.ArrowLeft), ("right", NamedKey.ArrowRight),
                    ("up", NamedKey.ArrowUp), ("down", NamedKey.ArrowDown) })
                {
                    if (Neighbor(key) == null) continue;
                    yield return ("panes.focus_" + side, "arrow-" + side, () => PositionPane(key, false, false));
                    yield return ("panes.swap_" + side, "arrow-" + side, () => PositionPane(key, true, false));
                    if (ActivePane.Thread.SessionId.Length > 0)
                        yield return ("panes.move_" + side, "arrow-" + side, () => PositionPane(key, false, true));
                }
                yield return ("panes.focus_next", "chevron-right", () => FocusNextPane(1));
                yield return ("panes.focus_previous", "chevron-left", () => FocusNextPane(-1));
            }
        }
        foreach (var (n, key, icon) in new[] { (1, "single", "square"), (2, "columns", "columns-2"),
            (3, "one_beside_two", "layout-dashboard"), (4, "grid", "layout-dashboard") })
            if (CanPreset(n, ActivePane)) yield return ("panes.layout_" + key, icon, () => Preset(n));
        if (CanSpread(ActivePane))
            yield return ("panes.spread_agents", "users", () => _ = SpreadThreads());
    }

    private Node PaneBody(Pane slot)
    {
        var owner = paneOwner ?? this;
        void Activate()
        {
            owner.GroupWindow?.ActivateClient(owner);
            if (owner.ActivePaneId != slot.Id) owner.ActivePaneId = slot.Id;
        }
        List<MenuEntry> Menus()
        {
            var menus = new List<MenuEntry>
            {
                MenuFlyoutItem(L("preview.back"), WindowMenuAnchor.Action(window, () => owner.GoBack(slot, -1)), isEnabled: () => slot.Cursor > 0),
                MenuFlyoutItem(L("preview.forward"), WindowMenuAnchor.Action(window, () => owner.GoBack(slot, 1)), isEnabled: () => slot.Cursor + 1 < slot.History.Count)
            };
            void Add(string key, Action action) => menus.Add(MenuFlyoutItem(L(key), WindowMenuAnchor.Action(window, () => { Activate(); action(); })));
            if (owner.CanSplitPane(slot, false)) Add("panes.split_right", () => owner.SplitActivePane(false));
            if (owner.CanSplitPane(slot, true)) Add("panes.split_down", () => owner.SplitActivePane(true));
            if (owner.MultiplePanes)
            {
                Add(owner.Zoomed ? "panes.unzoom" : "panes.zoom", owner.ToggleZoom);
                Add("panes.focus_next", () => owner.FocusNextPane(1));
                Add("panes.focus_previous", () => owner.FocusNextPane(-1));
                Add("panes.close", () => owner.CloseActivePane(false));
                Add("panes.close_others", () => owner.CloseActivePane(true));
            }
            foreach (var (count, key) in new[] { (1, "single"), (2, "columns"), (3, "one_beside_two"), (4, "grid") })
                if (owner.CanPreset(count, slot)) Add("panes.layout_" + key, () => owner.Preset(count));
            if (owner.CanSpread(slot)) Add("panes.spread_agents", () => _ = owner.SpreadThreads());
            return menus;
        }
        Node Header() => new ChatHeader(this, owner, slot, Menus);
        Node Thread()
        {
            if (SessionId.Length > 0 && HasOpenTools) return ToolDock(Header);
            if (SessionId.Length == 0 && owner.PaneList.Count() > 1)
            {
                var prompt = Column(Design.Icon("columns-2", 24), Text(L("panes.waiting")).FontSize(16))
                    .Gap(8).Foreground(Design.Muted).AlignItems(Align.Center).Justify(Justify.Center);
                var close = Design.IconButton("close", L("panes.close"), () => { Activate(); owner.CloseActivePane(false); });
                return Stack(prompt.AlignSelf(Align.Stretch),
                    Row(close).Padding(8).AlignSelf(Align.End, Align.Start)).Grow();
            }
            Node body = SessionId.Length > 0 ? ConversationWithToolRail() : MainPage == "tools" ? ToolsView() : Conversation();
            return Column(Header(), body.Grow()).AlignItems(Align.Stretch).Grow();
        }
        var surface = Column(
            Show(() => Error.Length > 0 && paneOwner != null, () => Text(() => Error).Wrap()),
            Dynamic(Thread).Grow()).AlignItems(Align.Stretch).Grow()
            .OnPointerPressed(_ => Activate()).OnKeyDown(_ => Activate());
        return slot.Surface = Design.Compact ? surface : owner.PaneTarget(slot, surface);
    }
}

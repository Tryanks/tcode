using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private abstract record PaneLayout;
    private sealed record Pane(int Id, Replica Thread) : PaneLayout
    {
        public Workspace? View { get; set; }
        public string Screen { get; set; } = "chat";
        public string? PendingEntry { get; set; }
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
        openLatest = false;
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

    private void SplitActivePane(bool vertical)
    {
        if (PaneList.Count() >= 6) return;
        var from = ActivePane;
        var into = new Pane(++nextPaneId, new Replica());
        layout = ChangePane(LayoutTree, from, new Split(from, into, vertical));
        ActivePaneId = into.Id;
        PaneZoom = false;
        Page = "chat";
        PaneRevision++;
    }

    private void FocusNextPane(int direction)
    {
        var panes = PaneList.ToArray();
        int current = Array.IndexOf(panes, ActivePane);
        ActivePaneId = panes[(current + direction % panes.Length + panes.Length) % panes.Length].Id;
        Page = "chat";
        var active = ActivePane;
        window.Post(() => active.FocusTarget?.Focus());
    }

    private void SelectPaneSession(string session, Pane target)
    {
        var existing = session.Length == 0 ? null : PaneList.FirstOrDefault(p => p.Thread.SessionId == session);
        var slot = existing ?? target;
        ActivePaneId = slot.Id;
        Page = "chat";
        slot.Screen = "chat";
        SaveDeviceNavigation(session, "chat");
        if (session.Length > 0 && (slot.Cursor < 0 || slot.History[slot.Cursor] != session))
        {
            if (slot.Cursor + 1 < slot.History.Count) slot.History.RemoveRange(slot.Cursor + 1, slot.History.Count - slot.Cursor - 1);
            slot.History.Add(session);
            slot.Cursor = slot.History.Count - 1;
        }
        if (slot.View != null) slot.View.SelectThisPane(session);
        else slot.Thread.Select(session);
        if (slot.Id == 0 && session.Length == 0) Page = "chat";
    }

    private void OpenBeside(string id)
    {
        if (PaneList.FirstOrDefault(p => p.Thread.SessionId == id) is { } existing)
        {
            SelectPaneSession(id, existing);
            return;
        }
        if (PaneList.Count() >= 6) return;
        SplitActivePane(false);
        SelectPaneSession(id, ActivePane);
    }

    private void CloseActivePane(bool others)
    {
        var active = ActivePane;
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
        ActivePaneId = 0;
        PaneZoom = false;
        PaneRevision++;
    }

    private long? PaneCursor(string? id) =>
        PaneList.FirstOrDefault(p => p.Thread.SessionId == id)?.Thread.HistoryEnd;

    private bool ObservesTerminal(JsonNode envelope) => envelope["topic"]?["content"] is JsonObject content &&
        (paneOwner ?? this).subscriptions.Contains(this, "terminal", content);

    private void DeliverPaneEvents(JsonNode envelope, bool threadEvent)
    {
        string? session = (string?)envelope["topic"]?["content"]?["session_id"];
        var topic = (string?)envelope["topic"]?["type"];
        var type = (string?)envelope["event"]?["type"];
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
                if (session != null && session != slot.Thread.SessionId) continue;
                if (topic == "terminal" && !view.ObservesTerminal(envelope)) continue;
                if (!slot.Thread.Accept(envelope)) continue;
            }
            view.OnToolsEvent(envelope);
            view.OnConversationEvent(envelope);
            view.Refresh();
        }
    }

    private Node BuildChildPane()
    {
        var slot = paneSlot!;
        slot.View = this;
        SessionId = slot.Thread.SessionId;
        Page = slot.Screen;
        if (slot.PendingEntry is { } entry && SessionId.Length > 0)
        {
            messageHit = (SessionId, entry);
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

    private Node HostPanes() => Column(
        Wrap(
            SubtleButton(L("sidebar.expand"), ToggleSidebar).Visible(() => SidebarCollapsed && window.Size.Width >= 900),
            SubtleButton(L("mobile.threads"), () => Page = "threads").Visible(() => window.Size.Width < 900),
            SubtleButton(L("mobile.thread"), () => ShowPanePage("chat")),
            SubtleButton(L("terminal.title") + " / " + L("diff.title"), () => ShowPanePage("tools")).TestId("open-tools-dock"),
            SubtleButton(L("settings.title"), () => Page = "settings")
                .Visible(() => window.Size.Width < 900 || SidebarCollapsed || groupSidebar?.Invoke() == true)
        ).Gap(5).Padding(8),
        Show(() => Page == "settings", SettingsView, () =>
            Show(() => Page == "palette", PaletteView, () =>
                Show(() => Page is "family" or "settled", () => Dynamic(ThreadBrowserView), () =>
                Dynamic(() =>
                {
                    _ = PaneRevision;
                    bool single = window.Size.Width < 900 || PaneZoom;
                    return DrawPane(single ? ActivePane : LayoutTree);
                }).Grow()).Grow()).Grow()).Grow()
    ).AlignItems(Align.Stretch).Grow();

    private void ShowPanePage(string page)
    {
        var slot = ActivePane;
        slot.Screen = page;
        SaveDeviceNavigation(slot.Thread.SessionId, page);
        if (slot.View is { } view) view.Page = page;
        Page = slot.Id == 0 ? page : "chat";
    }

    private Node DrawPane(PaneLayout tree)
    {
        if (tree is Pane leaf) return leaf.Id == 0 ? PaneBody(leaf) : new Workspace(this, leaf).Grow();
        var split = (Split)tree;
        return SplitPanel(DrawPane(split.First), DrawPane(split.Second),
            split.Vertical ? Orientation.Vertical : Orientation.Horizontal, 100, 100,
            () => split.Position.Value, v => split.Position.Value = v).Grow();
    }

    private Node PaneBody(Pane slot)
    {
        var owner = paneOwner ?? this;
        void Activate()
        {
            if (owner.ActivePaneId != slot.Id) owner.ActivePaneId = slot.Id;
        }
        var menus = new List<MenuEntry>
        {
            MenuFlyoutItem(L("preview.back"), () => owner.GoBack(slot, -1), isEnabled: () => slot.Cursor > 0),
            MenuFlyoutItem(L("preview.forward"), () => owner.GoBack(slot, 1), isEnabled: () => slot.Cursor + 1 < slot.History.Count)
        };
        void Add(string key, Action action) => menus.Add(MenuFlyoutItem(L(key), () => { Activate(); action(); }));
        if (owner.PaneList.Count() < 6)
        {
            Add("panes.split_right", () => owner.SplitActivePane(false));
            Add("panes.split_down", () => owner.SplitActivePane(true));
        }
        if (owner.PaneList.Count() > 1)
        {
            Add(owner.PaneZoom ? "panes.unzoom" : "panes.zoom", () => owner.PaneZoom = !owner.PaneZoom);
            Add("panes.focus_next", () => owner.FocusNextPane(1));
            Add("panes.focus_previous", () => owner.FocusNextPane(-1));
            Add("panes.close", () => owner.CloseActivePane(false));
            Add("panes.close_others", () => owner.CloseActivePane(true));
        }
        foreach (var (count, key) in new[] { (1, "single"), (2, "columns"), (3, "one_beside_two"), (4, "grid") })
            Add("panes.layout_" + key, () => owner.Preset(count));
        Add("panes.spread_agents", () => _ = owner.SpreadThreads());
        var label = Text(() =>
        {
            _ = owner.IndexRevision;
            return (string?)ThreadMeta(SessionId)?["title"] ??
                (owner.PaneList.Count() > 1 ? L("panes.waiting") : "");
        }).Grow().Wrap();
        var current = Spacer().Width(3).Height(18).Background(FluentColors.AccentFillColorDefault)
            .Visible(() => owner.PaneList.Count() > 1 && owner.ActivePaneId == slot.Id);
        var menu = SubtleButton(L("panes.menu")).MenuFlyout(menus.ToArray()).TestId("pane-menu-" + slot.Id);
        slot.FocusTarget = menu;
        return slot.Surface = Column(Row(current, label, menu).Padding(4).Gap(4),
            Show(() => Error.Length > 0 && paneOwner != null, () => Text(() => Error).Wrap()),
            Dynamic(() => Page == "tools" ? (SessionId.Length == 0 ? ToolsView() : ToolDock()) :
                SessionId.Length == 0 && owner.PaneList.Count() > 1
                    ? Button(L("chat.choose_project"), () => { Activate(); owner.Page = "threads"; })
                    : Conversation()).Grow()
        ).AlignItems(Align.Stretch).Grow().OnPointerPressed(_ => Activate()).OnKeyDown(_ => Activate());
    }
}

using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Input;
using Fuju.Platform;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private enum ArrangeSection { Pinned, Active, Settled }
    private sealed record ThreadDrag(Workspace Host, string Session, int Access);
    private static readonly DataFormat ArrangeFormat = DataFormat.Custom("application/x-tcode-arrange-thread");
    private string? arrangeProject;
    private string arrangeOrigin = "threads";
    [State] private partial bool ArrangeSettledOpen { get; set; }

    private void OpenArrangeThreads(string id)
    {
        window.Post(() =>
        {
            if (Unmounted.IsCancellationRequested || ViewOnly || ThreadMeta(id) is not { } row) return;
            if (!HostIsVisible && groupSidebar?.Invoke() == true) ActivateForNotification?.Invoke();
            if (!HostIsVisible) return;
            arrangeOrigin = groupSidebar?.Invoke() == true ? "threads" : Page;
            arrangeProject = GroupedSidebar ? (string?)row["project_id"] :
                groupSidebar?.Invoke() == true ? null : OptionalValue(ProjectFilter);
            ArrangeSettledOpen = false;
            Page = "arrange";
        });
    }

    private Node ArrangeThreadsView()
    {
        var done = Row(Text(L("sidebar.arrange_done")).FontSize(16).LineHeight(24)).AlignItems(Align.Center).Padding(12, 0).Height(32)
            .Role(SemanticRole.Button).Focusable().AccessibleName(L("sidebar.arrange_done")).Clickable(() => Page = arrangeOrigin).TestId("arrange-done");
        var header = CompactNavigationBar(() => "", () => "", () => { }, () => false, () => done);
        var title = Text(L("sidebar.arrange_title")).FontSize(20).LineHeight(28).FontWeight(600).Padding(16, 8, 16, 0);
        var hint = Text(L("sidebar.arrange_hint")).FontSize(14).LineHeight(20).Foreground(Design.Muted).Wrap().Padding(16, 8);
        return Column(header, title, hint, ScrollView(Dynamic(ArrangeRows)).Grow()).AlignItems(Align.Stretch)
            .Background(DesignWindow.CompactPageSurface).Grow().TestId("arrange-threads");
    }

    private IReadOnlyList<Workspace> ArrangeHosts(string? project)
    {
        if (project != null || groupSidebar?.Invoke() != true) return [this];
        return PaletteHosts().Where(host => host.IsMounted && host.Online && (string?)host.Scope?["type"] == "full").ToList();
    }

    private IEnumerable<ListedThread> ArrangeList(string? project)
    {
        foreach (var host in ArrangeHosts(project))
        {
            _ = host.IndexRevision;
            _ = host.ThreadBrowserRevision;
            _ = host.ProjectSectionsRevision;
            var items = host.Common.Sessions.Values.Concat(host.SidebarSettled(project)).DistinctBy(row => (string?)row["id"]);
            foreach (var row in items)
                if (InThreadRoster(row) && host.InThreadList(row, project)) yield return new(host, row);
        }
    }

    private void DragThread(Node node, string id) => node.DragSource(() =>
    {
        GestureFeedback.Threshold(node);
        var drag = new ThreadDrag(this, id, threadAccessRevision);
        return new DragContent { AllowedEffects = DragEffects.Move }.Add(ArrangeFormat, () => drag);
    });

    private void DesktopThreadDrag(Node node, string id)
    {
        DragThread(node, id);
        node.DropTarget(DragEffects.Move, ArrangeFormat).DragOver(style => style.Background(Design.Active))
            .OnDrop(e =>
            {
                if (e.Data.GetLocal(ArrangeFormat) is not ThreadDrag drag || ThreadMeta(id) is not { } row) return;
                string? project = GroupedSidebar ? (string?)row["project_id"] : OptionalValue(ProjectFilter);
                var section = IsRowSettled(row) ? ArrangeSection.Settled :
                    row["pinned_at"] != null ? ArrangeSection.Pinned : ArrangeSection.Active;
                DropThread(drag, section, new ListedThread(this, row), e.LocalPosition.Y >= node.Bounds.Height / 2, project);
            });
    }

    private void DropThread(ThreadDrag drag, ArrangeSection section, ListedThread? at, bool after, string? project)
    {
        var host = drag.Host;
        if (ViewOnly || !Online || !host.Online || host.ViewOnly || !host.IsMounted ||
            host.threadAccessRevision != drag.Access || !ArrangeHosts(project).Contains(host) ||
            at is { } target && (target.Host == host && target.Id == drag.Session || !target.Host.Online)) return;
        host.PlaceArrangedThread(drag.Session, section, at, after, project);
    }

    private Node ArrangeRows()
    {
        var all = OrderThreads(ArrangeList(arrangeProject)).ToList();
        var pinned = all.Where(t => t.Pinned).ToList();
        var active = all.Where(t => !t.Pinned && !IsRowSettled(t.Meta)).ToList();
        var settled = all.Where(t => IsRowSettled(t.Meta)).ToList();
        var loaded = settled.CountBy(thread => thread.Host).ToDictionary();
        var remaining = ArrangeHosts(arrangeProject)
            .Select(host => (Host: host, Count: host.SidebarSettledCount(arrangeProject) - loaded.GetValueOrDefault(host)))
            .Where(page => page.Count > 0).ToArray();
        void Fetch(bool more)
        {
            foreach (var page in remaining) _ = page.Host.FetchSidebarSettled(arrangeProject, more);
        }
        void ToggleSettled()
        {
            ArrangeSettledOpen = !ArrangeSettledOpen;
            if (ArrangeSettledOpen) Fetch(false);
        }
        var rows = Column().AlignItems(Align.Stretch);
        void Group(List<ListedThread> items, ArrangeSection section, string countKey)
        {
            int total = items.Count + (section == ArrangeSection.Settled ? remaining.Sum(page => page.Count) : 0);
            string count = L("sidebar." + countKey).Replace("%{count}", total.ToString());
            Node caption = Text(count).FontSize(12).LineHeight(16).FontWeight(500).Foreground(Design.Muted).Padding(16, 12, 16, 4);
            if (section == ArrangeSection.Settled)
                caption = Row(Design.Icon(ArrangeSettledOpen ? "chevron-down" : "chevron-right", 12), Text(count))
                    .FontSize(12).Foreground(Design.Muted).Padding(16, 0).Gap(8).Height(44)
                    .AlignItems(Align.Center).Role(SemanticRole.Button).AccessibleName(count).Clickable(ToggleSettled);
            rows.Add(Target(caption, section));
            if (section == ArrangeSection.Pinned && items.Count == 0)
                rows.Add(Target(Text(L("sidebar.arrange_pinned_empty")).FontSize(12).LineHeight(16).Foreground(Design.Muted).Padding(12, 16).Wrap(), section));
            if (section == ArrangeSection.Settled && !ArrangeSettledOpen) return;
            foreach (var entry in items)
            {
                var (host, row) = entry;
                string id = entry.Id;
                string label = (string?)row["title"] ?? id;
                var handle = Row(Design.Icon("grip-vertical", 20)).Width(44).Height(44).AlignItems(Align.Center)
                    .Justify(Justify.Center).Foreground(Design.Muted).Role(SemanticRole.Button)
                    .AccessibleName(L("sidebar.arrange_handle").Replace("%{title}", label)).TestId("arrange-handle-" + id);
                if (!host.ViewOnly) host.DragThread(handle, id);
                var text = Column(Text(label).FontSize(16).LineHeight(24).MaxLines(2)
                    .Foreground(section == ArrangeSection.Settled ? Design.Muted : Design.Ink)).Gap(2).MinWidth(0).Grow();
                string? project = (string?)host.Common.Projects.GetValueOrDefault((string?)row["project_id"] ?? "")?["name"];
                string? name = groupSidebar?.Invoke() == true ? host.HostLabel?.Invoke() : null;
                string location = string.Join(" · ", new[] { project, name }.Where(s => !string.IsNullOrEmpty(s)));
                if (location.Length > 0)
                    text.Add(Text(location).FontSize(14).LineHeight(20).Foreground(Design.Muted).MaxLines(1));
                rows.Add(Target(Row(text, handle).Padding(16, 8, 4, 8).Gap(12).MinHeight(56).AlignItems(Align.Center), section, entry));
            }
        }
        Node Target(Node node, ArrangeSection section, ListedThread? at = null) =>
            node.DropTarget(DragEffects.Move, ArrangeFormat).DragOver(style => style.Background(Design.Hover))
                .OnDragEnter(e =>
                {
                    if (e.Data.GetLocal(ArrangeFormat) is ThreadDrag drag && drag.Access == drag.Host.threadAccessRevision &&
                        (at == null || at.Value.Host != drag.Host || at.Value.Id != drag.Session))
                        GestureFeedback.Selection(node);
                })
                .OnDrop(e =>
                {
                    if (Page == "arrange" && e.Data.GetLocal(ArrangeFormat) is ThreadDrag drag)
                        DropThread(drag, section, at, e.LocalPosition.Y >= node.Bounds.Height / 2, arrangeProject);
                });
        Group(pinned, ArrangeSection.Pinned, "pinned_count");
        Group(active, ArrangeSection.Active, "active_count");
        Group(settled, ArrangeSection.Settled, "settled_count");
        if (ArrangeSettledOpen && remaining.Length > 0)
        {
            var batch = remaining.Sum(page => Math.Min(MoreSettledRows, page.Count));
            rows.Add(SubtleButton(L("sidebar.show_more_settled").Replace("%{count}", batch.ToString()), () => Fetch(true)));
        }
        return rows;
    }

    private void PlaceArrangedThread(string id, ArrangeSection to, ListedThread? at, bool after, string? project)
    {
        if (!Online || ViewOnly || ThreadMeta(id) is not { } moved || !InThreadRoster(moved) ||
            !InThreadList(moved, project)) return;
        bool wasPinned = moved["pinned_at"] != null;
        if (to == ArrangeSection.Settled)
        {
            if (!IsRowSettled(moved) && (bool?)Common.Activity?[id]?["settle_blocked"] != true)
                _ = ChangeThread("settle_session", moved);
            return;
        }
        if (to == ArrangeSection.Active)
        {
            if (wasPinned) _ = ChangeThread("unpin_session", moved);
            else if (IsRowSettled(moved)) Command("unsettle_session", SessionFields(id));
            return;
        }
        var source = new ListedThread(this, moved);
        var visible = OrderThreads(ArrangeList(project).Where(row => row.Pinned && !row.Matches(source))).ToList();
        int index = at is { } anchor ? visible.FindIndex(row => row.Matches(anchor)) : 0;
        if (index < 0) return;
        if (at != null && after) index++;
        var included = visible.Select(row => (row.Host, row.Id)).ToHashSet();
        var reserved = ArrangeHosts(project).SelectMany(host => host.Common.Sessions.Values
            .Where(row => row["pinned_at"] != null && !included.Contains((host, (string)row["id"]!)))
            .Select(row => (string?)row["pin_order"])).OfType<string>().ToHashSet(StringComparer.Ordinal);
        string? before = index == 0 ? "" : visible[index - 1].PinOrder;
        string? next = index == visible.Count ? "" : visible[index].PinOrder;
        static bool ValidKey(string? key) => key != null &&
            (key.Length == 0 || key[^1] != 'a' && key.All(c => c is >= 'a' and <= 'z'));
        if (before != null && next != null && ValidKey(before) && ValidKey(next) &&
            (next.Length == 0 || string.CompareOrdinal(before, next) < 0))
        {
            string key = BetweenPinKeys(before, next);
            while (reserved.Contains(key)) key = BetweenPinKeys(key, next);
            SavePinnedRank(id, key, wasPinned);
            return;
        }
        if (visible.Any(row => row.Host.ViewOnly)) return;
        visible.Insert(index, source);
        long slots = 26 * 26;
        int width = 2;
        int count = visible.Count + reserved.Count;
        while (slots <= (count + 1L) * 2) { slots *= 26; width++; }
        int cursor = 0;
        for (int position = 1; cursor < visible.Count; position++)
        {
            long rank = (long)Math.Round((double)slots * position / (count + 1L), MidpointRounding.AwayFromZero);
            if (rank % 26 == 0) rank++;
            var chars = new char[width];
            for (int j = width - 1; j >= 0; j--) { chars[j] = (char)('a' + rank % 26); rank /= 26; }
            string key = new(chars);
            if (reserved.Contains(key)) continue;
            var row = visible[cursor++];
            if (row.PinOrder != key || !row.Pinned) row.Host.SavePinnedRank(row.Id, key, row.Pinned);
        }
    }

    private void SavePinnedRank(string id, string key, bool existing) => Command(existing ? "reorder_pinned" : "pin_session",
        new JsonObject { ["session_id"] = id, ["order_key"] = key });

    private static string BetweenPinKeys(string lower, string upper)
    {
        var result = new StringBuilder();
        int index = 0;
        bool bounded = upper.Length > 0;
        while (true)
        {
            int lo = index < lower.Length ? lower[index] - 'a' : 0;
            int hi = bounded && index < upper.Length ? upper[index] - 'a' : 26;
            if (hi - lo > 1) return result.Append((char)('a' + (lo + hi + 1) / 2)).ToString();
            if (hi != lo && bounded && index + 1 < upper.Length) return result.Append(upper[index]).ToString();
            result.Append((char)('a' + lo));
            bounded = bounded && lo == hi;
            index++;
        }
    }
}

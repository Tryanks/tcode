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
    private sealed record ThreadDrag(string Host, string Session);
    private static readonly DataFormat ArrangeFormat = DataFormat.Custom("application/x-tcode-arrange-thread");
    private string? arrangeProject;
    private string arrangeOrigin = "threads";
    [State] private partial bool ArrangeSettledOpen { get; set; }

    private void OpenArrangeThreads(string id)
    {
        // The flyout closes after its action returns. Keep its owner mounted until that completes.
        window.Post(() =>
        {
            if (Unmounted.IsCancellationRequested || ViewOnly || ThreadMeta(id) is not { } row) return;
            arrangeOrigin = Page;
            arrangeProject = GroupedSidebar ? (string?)row["project_id"] : null;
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

    private Node ArrangeRows()
    {
        _ = IndexRevision;
        _ = ThreadBrowserRevision;
        _ = ProjectSectionsRevision;
        var all = Common.Sessions.Values.Concat(SidebarSettled(arrangeProject)).DistinctBy(t => (string?)t["id"])
            .Where(t => InThreadRoster(t) && (arrangeProject == null || (string?)t["project_id"] == arrangeProject)).ToList();
        var pinned = OrderedPinned(all.Where(t => !IsRowSettled(t))).ToList();
        var active = OrderActiveThreads(all.Where(t => t["pinned_at"] == null && !IsRowSettled(t))).ToList();
        var settled = all.Where(IsRowSettled)
            .OrderByDescending(t => (long?)(t["settled_at"] ?? t["updated_at"])).ToList();
        var rows = Column().AlignItems(Align.Stretch);
        void Group(List<JsonNode> items, ArrangeSection section, string countKey)
        {
            string count = L("sidebar." + countKey).Replace("%{count}", items.Count.ToString());
            Node caption = Text(count).FontSize(12).LineHeight(16).FontWeight(500).Foreground(Design.Muted).Padding(16, 12, 16, 4);
            if (section == ArrangeSection.Settled)
                caption = Row(Design.Icon(ArrangeSettledOpen ? "chevron-down" : "chevron-right", 12), Text(count))
                    .FontSize(12).Foreground(Design.Muted).Padding(16, 0).Gap(8).Height(44)
                    .AlignItems(Align.Center).Role(SemanticRole.Button).Clickable(() => ArrangeSettledOpen = !ArrangeSettledOpen);
            rows.Add(Target(caption, section));
            if (section == ArrangeSection.Pinned && items.Count == 0)
                rows.Add(Target(Text(L("sidebar.arrange_pinned_empty")).FontSize(12).LineHeight(16).Foreground(Design.Muted).Padding(12, 16).Wrap(), section));
            if (section == ArrangeSection.Settled && !ArrangeSettledOpen) return;
            foreach (var row in items)
            {
                string id = (string)row["id"]!;
                string label = (string?)row["title"] ?? id;
                var handle = Row(Design.Icon("grip-vertical", 20)).Width(44).Height(44).AlignItems(Align.Center)
                    .Justify(Justify.Center).Foreground(Design.Muted).Role(SemanticRole.Button)
                    .AccessibleName(L("sidebar.arrange_handle").Replace("%{title}", label)).TestId("arrange-handle-" + id);
                if (!ViewOnly) handle.DragSource(() => new DragContent { AllowedEffects = DragEffects.Move }
                    .Add(ArrangeFormat, () => new ThreadDrag(HostId, id)));
                var text = Column(Text(label).FontSize(16).LineHeight(24).MaxLines(2)
                    .Foreground(section == ArrangeSection.Settled ? Design.Muted : Design.Ink)).Gap(2).MinWidth(0).Grow();
                if (Common.Projects.GetValueOrDefault((string?)row["project_id"] ?? "") is { } project)
                    text.Add(Text((string?)project["name"] ?? "").FontSize(14).LineHeight(20).Foreground(Design.Muted).MaxLines(1));
                rows.Add(Target(Row(text, handle).Padding(16, 8, 4, 8).Gap(12).MinHeight(56).AlignItems(Align.Center), section, id));
            }
        }
        Node Target(Node node, ArrangeSection section, string? at = null) =>
            node.DropTarget(DragEffects.Move, ArrangeFormat).DragOver(style => style.Background(Design.Hover))
                .OnDrop(e =>
                {
                    if (ViewOnly || Page != "arrange" || e.Data.GetLocal(ArrangeFormat) is not ThreadDrag drag ||
                        drag.Host != HostId || drag.Session == at) return;
                    PlaceArrangedThread(drag.Session, section, at, e.LocalPosition.Y >= node.Bounds.Height / 2, arrangeProject);
                });
        Group(pinned, ArrangeSection.Pinned, "pinned_count");
        Group(active, ArrangeSection.Active, "active_count");
        if (settled.Count > 0) Group(settled, ArrangeSection.Settled, "settled_count");
        return rows;
    }

    private static IOrderedEnumerable<JsonNode> OrderedPinned(IEnumerable<JsonNode> rows) => rows
        .Where(row => row["pinned_at"] != null).OrderBy(row => row["pin_order"] == null)
        .ThenBy(row => (string?)row["pin_order"], StringComparer.Ordinal)
        .ThenByDescending(row => (long?)row["created_at"]).ThenBy(row => (string?)row["id"], StringComparer.Ordinal);

    private void PlaceArrangedThread(string id, ArrangeSection to, string? at, bool after, string? project)
    {
        if (ThreadMeta(id) is not { } moved || project != null && (string?)moved["project_id"] != project) return;
        bool wasPinned = moved["pinned_at"] != null;
        if (to == ArrangeSection.Settled)
        {
            if (!IsRowSettled(moved) && (bool?)Common.Activity?[id]?["settle_blocked"] != true)
                Command("settle_session", SessionFields(id));
            return;
        }
        if (to == ArrangeSection.Active)
        {
            if (wasPinned) Command("unpin_session", SessionFields(id));
            else if (IsRowSettled(moved)) Command("unsettle_session", SessionFields(id));
            return;
        }
        var all = OrderedPinned(Common.Sessions.Values).Where(row => (string?)row["id"] != id).ToList();
        var visible = all.Where(row => project == null || (string?)row["project_id"] == project).ToList();
        int index = at == null ? 0 : visible.FindIndex(row => (string?)row["id"] == at);
        if (index < 0) return;
        if (at != null && after) index++;
        var reserved = all.Except(visible).Select(row => (string?)row["pin_order"]).OfType<string>().ToHashSet(StringComparer.Ordinal);
        string? before = index == 0 ? "" : (string?)visible[index - 1]["pin_order"];
        string? next = index == visible.Count ? "" : (string?)visible[index]["pin_order"];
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
        // Legacy clients can leave pinned threads without a fractional key.
        visible.Insert(index, moved);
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
            if ((string?)row["pin_order"] != key || row["pinned_at"] == null)
                SavePinnedRank((string)row["id"]!, key, row["pinned_at"] != null);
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

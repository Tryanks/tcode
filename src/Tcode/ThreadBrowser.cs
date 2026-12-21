using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial long ThreadBrowserRevision { get; set; }
    [State] private partial string SettledSearch { get; set; } = "";
    [State] private partial bool RevealSettledAgents { get; set; }
    private readonly List<JsonNode> threadBrowserRows = [];
    private readonly Dictionary<string, JsonNode?> threadBrowserActivity = new();
    private JsonObject? settledCursor;
    private string? familyId;
    private string? settledProject;
    private bool canLoadSettled;
    private int threadBrowserRequest;

    private void ResetThreadBrowser()
    {
        threadBrowserRequest++;
        threadBrowserRows.Clear();
        settledCursor = null;
        familyId = null;
        canLoadSettled = false;
        RevealSettledAgents = false;
        ThreadBrowserRevision++;
    }

    private const int FirstSettledRows = 10, MoreSettledRows = 25;

    private sealed class SettledShelf
    {
        public readonly HashSet<string> Threads = new(StringComparer.Ordinal);
        public JsonObject? Cursor;
        public bool Loading;
    }

    private readonly Dictionary<string, SettledShelf> sidebarSettledPages = new(StringComparer.Ordinal);

    private static bool VisibleSettled(JsonNode row) => InThreadRoster(row) && IsRowSettled(row);

    private JsonObject SettledScope(string? project) => new()
    {
        ["project_id"] = project,
        ["except_projects"] = project == null
            ? new JsonArray(hiddenFromThreads.Order(StringComparer.Ordinal).Select(id => (JsonNode?)JsonValue.Create(id)).ToArray())
            : new JsonArray()
    };

    private IEnumerable<JsonNode> SidebarSettled(string? project, string? selected = null)
    {
        if (Scope == null) return [];
        IEnumerable<string> page = sidebarSettledPages.GetValueOrDefault(project ?? "*")?.Threads ?? [];
        return page.Append(selected ?? SessionId).Select(ThreadMeta).OfType<JsonNode>()
            .Where(row => VisibleSettled(row) && InThreadList(row, project));
    }

    private int SidebarSettledCount(string? project)
    {
        if (Scope == null) return 0;
        var counts = Common.SettledCounts;
        var reported = project != null ? (int?)counts?[project] :
            counts?.Where(pair => !hiddenFromThreads.Contains(pair.Key)).Sum(pair => (int?)pair.Value ?? 0);
        return reported ?? 0;
    }

    private static JsonObject? SettledCursor(JsonNode? last) => last == null ? null : new()
    {
        ["at"] = (last["settled_at"] ?? last["updated_at"])?.DeepClone(),
        ["id"] = last["id"]?.DeepClone()
    };

    private async Task FetchSidebarSettled(string? project, bool more = false)
    {
        var current = connection;
        if (current == null || !Online || Scope == null) return;
        var key = project ?? "*";
        if (!sidebarSettledPages.TryGetValue(key, out var shelf)) sidebarSettledPages.Add(key, shelf = new());
        if (shelf.Loading || !more && shelf.Threads.Count > 0) return;
        shelf.Loading = true;
        var response = await Query("settled_sessions", new()
        {
            ["scope"] = SettledScope(project), ["before"] = shelf.Cursor?.DeepClone(),
            ["limit"] = more ? MoreSettledRows : FirstSettledRows
        }).ConfigureAwait(false);
        window.Post(() =>
        {
            shelf.Loading = false;
            if (!Current(current) || sidebarSettledPages.GetValueOrDefault(key) != shelf || response?["content"] is not { } result) return;
            var rows = Entries(result["sessions"]).ToArray();
            foreach (var row in rows)
            {
                if ((string?)row["id"] is not { } id) continue;
                shelf.Threads.Add(id);
                browsedThreads[id] = row;
                threadBrowserActivity[id] = result["activity"]?[id];
            }
            shelf.Cursor = SettledCursor(rows.LastOrDefault());
            IndexRevision++;
        });
    }

    private async Task OpenSettledBrowser(string? project)
    {
        ResetThreadBrowser();
        settledProject = project;
        SettledSearch = "";
        Page = "settled";
        await LoadSettledRows(false);
    }

    private void OpenThreadFamily(string id)
    {
        SelectSession(id);
        var pane = paneOwner == null ? ActivePane.View ?? this : this;
        if (!pane.IsToolOpen("agents")) pane.OpenTool("agents");
    }

    private void AcceptThreadPage(JsonNode page, bool append)
    {
        if (!append) threadBrowserRows.Clear();
        var ids = threadBrowserRows.Select(m => m["id"]!.ToString()).ToHashSet();
        foreach (var row in Entries(page["sessions"]))
        {
            string id = row["id"]!.ToString();
            (paneOwner ?? this).browsedThreads[id] = row;
            if (ids.Add(id)) threadBrowserRows.Add(row);
            threadBrowserActivity[id] = page["activity"]?[id];
        }
        ThreadBrowserRevision++;
    }

    private async Task LoadSettledRows(bool append)
    {
        string query = SettledSearch.Trim();
        int request = ++threadBrowserRequest;
        var result = query.Length == 0
            ? await Query("settled_sessions", new() { ["scope"] = SettledScope(settledProject),
                ["before"] = append ? settledCursor?.DeepClone() : null, ["limit"] = ThreadsPerPage })
            : await Query("find_settled_sessions", new() { ["scope"] = SettledScope(settledProject), ["query"] = query, ["limit"] = 100 });
        if (request != threadBrowserRequest || Page != "settled" || result?["content"] is not { } page) return;
        var rows = Entries(page["sessions"]).ToArray();
        AcceptThreadPage(page, append);
        threadBrowserRows.RemoveAll(m => !InThreadList(m, settledProject));
        canLoadSettled = query.Length == 0 && rows.Length == ThreadsPerPage;
        settledCursor = SettledCursor(rows.LastOrDefault());
        ThreadBrowserRevision++;
    }

    private async Task LoadFamilyRows()
    {
        if (familyId is not { } id) return;
        var owner = paneOwner ?? this;
        int access = owner.threadAccessRevision;
        int request = ++threadBrowserRequest;
        var result = await Query("thread_family", SessionFields(id));
        bool Current() => request == threadBrowserRequest && owner.threadAccessRevision == access &&
            familyId == id && SessionId == id && !Unmounted.IsCancellationRequested;
        if (!Current() || result?["content"] is not { } page) return;
        AcceptThreadPage(page, false);
        var archive = await Query("archived_sessions");
        if (!Current()) return;
        foreach (var child in Entries(archive?["content"]?["sessions"]).Where(row =>
            Field(row, "parent_session_id") == id && row["native_subagent"] == null))
        {
            owner.browsedThreads[Field(child, "id")] = child;
            threadBrowserRows.Add(child);
        }
        ThreadBrowserRevision++;
    }

    private string ChildStatus(JsonNode? activity)
    {
        var labels = new List<string>();
        var agent = activity?["agent"];
        if ((string?)agent?["execution"] is { } execution) labels.Add(L("agents.state_" + execution));
        if ((string?)agent?["delivery"] == "awaiting_settle") labels.Add(L("agents.delivery_awaiting"));
        if ((string?)agent?["delivery"] == "not_delivered") labels.Add(L("agents.delivery_not_delivered"));
        if ((string?)agent?["delivery"] == "settled") labels.Add(L("sidebar.settled"));
        if ((string?)agent?["report"] is "reported" or "unreported" or "failed") labels.Add(L("agents.report_" + agent["report"]));
        if ((bool?)activity?["waiting_for_approval"] == true) labels.Add(L("sidebar.waiting_approval"));
        if ((bool?)activity?["waiting_for_input"] == true) labels.Add(L("sidebar.waiting_input"));
        return string.Join(" · ", labels);
    }

    private JsonNode? BrowserActivity(JsonNode row)
    {
        string id = (string)row["id"]!;
        return Common.Activity?[id] ?? threadBrowserActivity.GetValueOrDefault(id);
    }

    private Node SettledThreadRow(JsonNode meta)
    {
        string id = (string)meta["id"]!;
        string title = (string?)meta["title"] ?? id;
        var status = ChildStatus(BrowserActivity(meta));
        var heading = Row(Text(title).FontSize(14).FontWeight(500).Color(Design.Ink).Wrap().Grow())
            .AlignItems(Align.Center).Gap(4);
        if (!ViewOnly) heading.Add(SubtleButton(L("sidebar.unsettle"), async ct =>
        {
            await SendCommand("unsettle_session", SessionFields(id));
            await LoadSettledRows(false);
        }));
        return Column(heading, Text(status).FontSize(12).Color(Design.Muted).Wrap().Visible(() => status.Length != 0))
            .AlignItems(Align.Stretch).Gap(2).Padding(8, 6).CornerRadius(6)
            .Hover(style => style.Background(Design.Hover)).Clickable(() => SelectSession(id)).AccessibleName(title)
            .ContextMenu(ThreadManagementActions(id).ToArray());
    }

    private Node ThreadBrowserView()
    {
        var search = TextField(() => SettledSearch, v => SettledSearch = v).Placeholder(L("sidebar.search")).Grow();
        return Column(
            Row(Design.IconButton("arrow-left", L("settings.back"), OpenConversation),
                Text(L("sidebar.settled")).FontSize(16).FontWeight(500).Color(Design.Ink)).AlignItems(Align.Center).Gap(8).Height(52),
            Row(search, Button(L("sidebar.search"), async ct => await LoadSettledRows(false))).AlignItems(Align.Center).Gap(8),
            ScrollView(Dynamic(() =>
            {
                _ = ThreadBrowserRevision;
                _ = IndexRevision;
                var list = Column().AlignItems(Align.Stretch).Gap(2);
                foreach (var row in threadBrowserRows) list.Add(SettledThreadRow(row));
                if (canLoadSettled) list.Add(SubtleButton(L("sidebar.show_more"), async ct => await LoadSettledRows(true)));
                return list;
            })).Grow()).AlignItems(Align.Stretch).Gap(8).Padding(12).Grow();
    }
}

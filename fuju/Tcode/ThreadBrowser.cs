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
        threadBrowserActivity.Clear();
        settledCursor = null;
        familyId = null;
        canLoadSettled = false;
        RevealSettledAgents = false;
        ThreadBrowserRevision++;
    }

    private readonly Dictionary<string, List<string>> sidebarSettledPages = new(StringComparer.Ordinal);

    private static bool VisibleSettled(JsonNode row) => row["archived_at"] == null && row["parent_session_id"] == null &&
        row["native_subagent"] == null && (string?)row["draft_text"] != "" &&
        ((string?)row["settled_override"] == "settled" || row["settled_override"] == null && row["settled_at"] != null);

    private IEnumerable<JsonNode> SidebarSettled(string? project)
    {
        if ((string?)Scope?["type"] != "full") return [];
        IEnumerable<string> page = sidebarSettledPages.GetValueOrDefault(project ?? "") ?? [];
        return Common.Sessions.Values.Concat(page.Append(SessionId).Distinct().Select(ThreadMeta).OfType<JsonNode>())
            .DistinctBy(row => (string?)row["id"]).Where(row => VisibleSettled(row) && (project == null || (string?)row["project_id"] == project))
            .OrderByDescending(row => (long?)(row["settled_at"] ?? row["updated_at"]) ?? 0).ThenBy(row => (string?)row["id"], StringComparer.Ordinal);
    }

    private int SidebarSettledCount(string? project)
    {
        if ((string?)Scope?["type"] != "full") return 0;
        var counts = Common.SettledCounts;
        var reported = project != null ? (int?)counts?[project] : counts?.Sum(pair => (int?)pair.Value ?? 0);
        return Math.Max(reported ?? 0, SidebarSettled(project).Count());
    }

    private async Task FetchSidebarSettled(string? project)
    {
        var current = connection;
        if (current == null || (string?)Scope?["type"] != "full") return;
        int access = threadAccessRevision;
        var response = await Query("settled_sessions", new() { ["scope"] = new JsonObject { ["project_id"] = project }, ["limit"] = ThreadsPerPage });
        if (!Current(current) || access != threadAccessRevision || response?["content"] is not { } result) return;
        var ids = new List<string>();
        foreach (var row in Entries(result["sessions"]))
        {
            if ((string?)row["id"] is not { } id) continue;
            ids.Add(id);
            browsedThreads[id] = row;
        }
        sidebarSettledPages[project ?? ""] = ids;
        IndexRevision++;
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
        if (!append) { threadBrowserRows.Clear(); threadBrowserActivity.Clear(); }
        var ids = threadBrowserRows.Select(m => m["id"]!.ToString()).ToHashSet();
        foreach (var row in Entries(page["sessions"]))
        {
            string id = row["id"]!.ToString();
            browsedThreads[id] = row;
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
            ? await Query("settled_sessions", new() { ["scope"] = new JsonObject { ["project_id"] = settledProject },
                ["before"] = append ? settledCursor?.DeepClone() : null, ["limit"] = ThreadsPerPage })
            : await Query("find_settled_sessions", new() { ["query"] = query, ["limit"] = 100 });
        if (request != threadBrowserRequest || Page != "settled" || result?["content"] is not { } page) return;
        var rows = Entries(page["sessions"]).ToArray();
        AcceptThreadPage(page, append);
        if (settledProject != null) threadBrowserRows.RemoveAll(m => (string?)m["project_id"] != settledProject);
        canLoadSettled = query.Length == 0 && rows.Length == ThreadsPerPage;
        settledCursor = rows.LastOrDefault() is { } last ? new JsonObject
            { ["at"] = (last["settled_at"] ?? last["updated_at"])?.DeepClone(), ["id"] = last["id"]?.DeepClone() } : null;
        ThreadBrowserRevision++;
    }

    private async Task LoadFamilyRows()
    {
        if (familyId is not { } id) return;
        int request = ++threadBrowserRequest;
        var result = await Query("thread_family", SessionFields(id));
        if (request == threadBrowserRequest && familyId == id && IsToolOpen("agents") && result?["content"] is { } page)
            AcceptThreadPage(page, false);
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

    private async Task SettleFamily(string id)
    {
        if (ViewOnly) return;
        await SendCommand("settle_children", SessionFields(id));
        await LoadFamilyRows();
    }

    private Node ThreadBrowserRow(JsonNode meta, bool family)
    {
        string id = (string)meta["id"]!;
        var activity = Common.Activity?[id] ?? threadBrowserActivity.GetValueOrDefault(id);
        var status = ChildStatus(activity);
        string title = (string?)meta["title"] ?? id;
        var heading = Text(title).FontSize(14).FontWeight(500).Color(Design.Ink).Wrap().Grow();
        var actions = new List<Node>();
        if (!ViewOnly && !family)
            actions.Add(SubtleButton(L("sidebar.unsettle"), async ct =>
            {
                await SendCommand("unsettle_session", SessionFields(id));
                await LoadSettledRows(false);
            }));
        if (!ViewOnly && family && meta["parent_session_id"] != null && meta["archived_at"] == null)
        {
            string? delivery = (string?)activity?["agent"]?["delivery"];
            if (delivery == "awaiting_settle")
                actions.Add(SubtleButton(L("agents.settle"), async ct =>
                {
                    await SendCommand("settle_session", SessionFields(id));
                    await LoadFamilyRows();
                }));
            if (delivery is "running" or "awaiting_settle" && meta["native_subagent"] == null)
                actions.Add(SubtleButton(L("agents.cancel"), async ct =>
                {
                    if (await Form(L("agents.cancel_title"), Text(L("agents.cancel_description")).Wrap(), "agents.cancel") && !ViewOnly)
                    {
                        await SendCommand("cancel_agent", SessionFields(id));
                        await LoadFamilyRows();
                    }
                }));
        }
        var row = Column(Row(heading, Row(actions.ToArray()).Gap(4)).AlignItems(Align.Center).Gap(4),
            Text(status).FontSize(12).Color(Design.Muted).Wrap().Visible(() => status.Length != 0))
            .AlignItems(Align.Stretch).Gap(2).Padding(8, 6).CornerRadius(6)
            .Hover(style => style.Background(Design.Hover)).Clickable(() => SelectSession(id)).AccessibleName(title);
        return row.ContextMenu(ThreadManagementActions(id).ToArray());
    }

    internal Action<string, string, long?>? ActivateRemoteThread { get; set; }

    private IEnumerable<Node> RemoteChildRows(JsonNode parent)
    {
        foreach (var child in Entries(parent["remote_children"]))
        {
            string machine = child["machine"]!.ToString(), id = child["thread_id"]!.ToString();
            string? state = (string?)child["state"], pending = (string?)child["pending"];
            string name = GroupMachineTitle(machine);
            var labels = new List<string> { name, L(state switch
            {
                "reported" => "agents.report_reported", "failed" => "agents.report_failed",
                "cancelled" => "agents.state_cancelled", "settled" => "sidebar.settled",
                "machine_left" => "machines.dispatch.machine_left", _ => "agents.state_working"
            }) };
            if (pending != null) labels.Add(L("machines.dispatch.pending_" + pending).Replace("%{machine}", name));
            var buttons = new List<Node>();
            if (ActivateRemoteThread != null && Entries(Hosting?["group"]?["machines"]).Any(m => (string?)m["id"] == machine))
                buttons.Add(Button(L("agents.open_child"), () => ActivateRemoteThread?.Invoke(machine, id, null)));
            void AddAction(string op, string key)
            {
                if (ViewOnly || (string?)Scope?["type"] != "full" || pending == "cancel" || pending == op) return;
                buttons.Add(SubtleButton(L(key), async ct =>
                {
                    if (op == "cancel" && !await Form(L("agents.cancel_title"), Text(L("agents.cancel_description")).Wrap(), "agents.cancel")) return;
                    if (!ViewOnly && (string?)Scope?["type"] == "full")
                    {
                        await SendCommand("control_remote_child", new() { ["session_id"] = parent["id"]!.DeepClone(),
                            ["machine"] = machine, ["thread_id"] = id, ["op"] = op });
                        await LoadFamilyRows();
                    }
                }));
            }
            if (state == "running") AddAction("interrupt", "agents.stop");
            if (state is "reported" or "failed") AddAction("settle", "agents.settle");
            if (state is "running" or "reported" or "failed") AddAction("cancel", "agents.cancel");
            yield return Column(Text((string?)child["title"] ?? id).Wrap(), Text(string.Join(" · ", labels)).Wrap(),
                Wrap(buttons.ToArray()).Gap(5)).Padding(5);
        }
    }

    private Node OriginalAgentsPanel()
    {
        Effect.Start(() =>
        {
            var id = SessionId;
            Reactive.Untracked(() =>
            {
                ResetThreadBrowser();
                familyId = id;
                if (id.Length > 0) _ = LoadFamilyRows();
                return true;
            });
        });
        return Dynamic(RenderFamilyPanel);
    }

    private Node RenderFamilyPanel()
    {
        _ = Revision;
        _ = IndexRevision;
        _ = ThreadBrowserRevision;
        string lead = familyId ?? SessionId;
        var family = threadBrowserRows.Where(row => (string?)row["parent_session_id"] == lead);
        var childRows = Common.Sessions.Values.Where(row => (string?)row["parent_session_id"] == lead)
            .Concat(family).DistinctBy(row => (string?)row["id"]).ToList();
        var native = lead == SessionId ? Entries(SessionStatus?["native_subagents"]).ToList() : [];
        var remotes = ThreadMeta(lead) is { } parent ? RemoteChildRows(parent).ToList() : [];
        if (childRows.Count + native.Count + remotes.Count == 0) return ToolEmpty("users", "agents.empty_title");
        var content = Column().AlignItems(Align.Stretch).Padding(12).Gap(6);
        if (!ViewOnly) content.Add(Button(L("agents.settle_all"), async ct => await SettleFamily(lead))
            .Enabled(() => childRows.Any(row => (string?)(Common.Activity?[(string)row["id"]!] ?? threadBrowserActivity.GetValueOrDefault((string)row["id"]!))?["agent"]?["delivery"] == "awaiting_settle")));
        var settled = childRows.Where(row => (string?)(Common.Activity?[(string)row["id"]!] ?? threadBrowserActivity.GetValueOrDefault((string)row["id"]!))?["agent"]?["delivery"] == "settled").ToHashSet();
        foreach (var row in childRows.Where(row => !settled.Contains(row))) content.Add(ThreadBrowserRow(row, true));
        foreach (var remote in remotes) content.Add(remote);
        foreach (var agent in native)
            content.Add(Column(Text((string?)agent["description"] ?? (string?)agent["agent_type"] ?? "").FontWeight(500).Wrap(),
                Text((string?)agent["status"] ?? "").FontSize(12).Color(Design.Muted)).AlignItems(Align.Stretch).Gap(2).Padding(8));
        if (settled.Count > 0)
        {
            content.Add(Row(Design.Icon(RevealSettledAgents ? "chevron-down" : "chevron-right", 12),
                Text(L("agents.settled_count").Replace("%{count}", settled.Count.ToString())).FontSize(12))
                .AlignItems(Align.Center).Gap(6).Foreground(Design.Muted).Clickable(() => RevealSettledAgents = !RevealSettledAgents));
            if (RevealSettledAgents) foreach (var row in settled) content.Add(ThreadBrowserRow(row, true));
        }
        return ScrollView(content).Grow();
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
                foreach (var row in threadBrowserRows) list.Add(ThreadBrowserRow(row, false));
                if (canLoadSettled) list.Add(SubtleButton(L("sidebar.show_more"), async ct => await LoadSettledRows(true)));
                return list;
            })).Grow()).AlignItems(Align.Stretch).Gap(8).Padding(12).Grow();
    }
}

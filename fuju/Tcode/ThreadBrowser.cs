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

    private static bool VisibleSettled(JsonNode row) => InThreadRoster(row) && IsRowSettled(row);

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
        var response = await Query("settled_sessions", new()
        {
            ["scope"] = new JsonObject { ["project_id"] = project }, ["limit"] = ThreadsPerPage
        }).ConfigureAwait(false);
        window.Post(() =>
        {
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

    private Node FamilyThreadRow(JsonNode meta)
    {
        string id = (string)meta["id"]!;
        string title = (string?)meta["title"] ?? id;
        var activity = BrowserActivity(meta);
        var agent = activity?["agent"];
        var execution = (string?)agent?["execution"];
        var delivery = (string?)agent?["delivery"];
        var report = (string?)agent?["report"];
        var tone = execution switch
        {
            "working" or "background" => Design.Blue,
            "waiting" => Design.WarningFill, "finished" => Design.SuccessFill,
            "failed" => Design.DangerFill, _ => Design.Muted,
        };
        bool compact = Design.Compact;
        Node? compactActions = null;
        var row = Column().AlignItems(Align.Stretch).Justify(Justify.Center).Gap(2)
            .Padding(compact ? 16 : 12, 8).MinHeight(compact ? 56 : 52).CornerRadius(compact ? 0 : 10)
            .Hover(style => style.Background(Design.Hover)).Clickable(() => SelectSession(id)).AccessibleName(title);
        var heading = Row(Stack().Width(8).Height(8).CornerRadius(4).Background(tone),
            Text(title).FontSize(compact ? 16 : 14).LineHeight(compact ? 24 : 20).MaxLines(1).MinWidth(0).Grow())
            .AlignItems(Align.Center).Gap(8);
        void Badge(string key, Fuju.Theming.ColorToken color, Fuju.Theming.ColorToken? fill = null)
        {
            var badge = Row(Text(L(key)).FontSize(12).LineHeight(16).FontWeight(500).Color(color))
                .AlignItems(Align.Center).Padding(8, 1).CornerRadius(6);
            if (fill is { } background) badge.Background(window.Theme.Get(background).WithAlpha(.12f));
            heading.Add(badge);
        }
        if (delivery == "awaiting_settle") Badge("agents.delivery_awaiting", Design.WarningFill, Design.WarningFill);
        if (delivery == "not_delivered") Badge("agents.delivery_not_delivered", Design.Muted);
        if (report == "reported") Badge("agents.report_reported", Design.Muted);
        if (report == "unreported") Badge("agents.report_unreported", Design.WarningFill, Design.WarningFill);
        if (report == "failed") Badge("agents.report_failed", Design.DangerFill, Design.DangerFill);
        if (meta["archived_at"] != null) Badge("agents.archived", Design.Muted);
        var menu = new List<MenuEntry>();
        if (!ViewOnly && meta["archived_at"] == null && meta["native_subagent"] == null)
        {
            var tools = Row().AlignItems(Align.Center).Gap(2);
            var hasFocus = new Signal<bool>(false);
            void Action(string icon, string key, Func<Task> perform)
            {
                var label = L(key);
                menu.Add(MenuFlyoutItem(label, () => _ = perform()));
                tools.Add(Design.IconButton(icon, label, () => _ = perform(), 12, 20)
                    .OnFocusChanged(focused => hasFocus.Value = focused));
            }
            async Task Run(string name)
            {
                if (ViewOnly) return;
                await SendCommand(name, SessionFields(id));
                await LoadFamilyRows();
            }
            if (delivery == "running") Action("square", "agents.stop", () => Run("interrupt"));
            if (delivery == "awaiting_settle") Action("circle-check", "agents.settle", () => Run("settle_session"));
            if (delivery is "running" or "awaiting_settle") Action("circle-x", "agents.cancel", async () =>
            {
                if (await Form(L("agents.cancel_title"), Text(L("agents.cancel_description")).Wrap(), "agents.cancel"))
                    await Run("cancel_agent");
            });
            if (menu.Count > 0)
            {
                if (compact)
                    compactActions = Design.IconButton("ellipsis", L("mobile.more_actions"), () => { }, 16, 44)
                        .MenuFlyout(menu.ToArray());
                else heading.Add(tools.InteractionStateFrom(row).Opacity(() => hasFocus.Value ? 1 : 0)
                    .Hover(style => style.Opacity(1)).FocusVisible(style => style.Opacity(1)));
            }
        }
        string kind = (string?)meta["provider"] ?? "";
        var details = Row().AlignItems(Align.Center).Gap(4).MinWidth(0);
        if (kind.Length > 0)
        {
            var mark = Design.Icon(HarnessMark(kind), 12);
            string profile = (string?)meta["profile_id"] ?? BuiltinProfile(kind);
            uint color = AccountColor(kind, profile, Settings?["profiles"]?[profile], profile == BuiltinProfile(kind));
            if (color != 0) mark.Foreground(Color.Hex(color));
            details.Add(mark);
        }
        var text = string.Join(" · ", new[] { ProviderTitle(kind), (string?)meta["model"] }
            .Where(value => !string.IsNullOrWhiteSpace(value)));
        if (text.Length > 0) details.Add(Text(text).FontSize(compact ? 14 : 12).LineHeight(compact ? 20 : 16)
            .MaxLines(1).Color(Design.Muted));
        if (execution != null)
        {
            if (text.Length > 0) details.Add(Text("·").FontSize(12).Color(Design.Muted));
            details.Add(Text(L("agents.state_" + execution)).FontSize(compact ? 14 : 12).Color(tone));
        }
        if (compactActions != null)
            row.Add(Row(Column(heading, details).Gap(2).AlignItems(Align.Stretch).MinWidth(0).Grow(), compactActions)
                .Gap(12).AlignItems(Align.Center));
        else
        {
            row.Add(heading);
            row.Add(details);
        }
        menu.AddRange(ThreadManagementActions(id));
        return row.ContextMenu(menu.ToArray());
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
        bool compact = Design.Compact;
        int inset = compact ? 16 : 12;
        var content = Column().AlignItems(Align.Stretch).Gap(compact ? 2 : 0)
            .Padding(compact ? 0 : 8, 0, compact ? 0 : 8, compact ? 14 : 12);
        string? Delivery(JsonNode row) => (string?)BrowserActivity(row)?["agent"]?["delivery"];
        var settled = childRows.Where(row => Delivery(row) == "settled").ToHashSet();
        var active = childRows.Where(row => !settled.Contains(row)).ToArray();
        int pending = active.Count(row => Delivery(row) == "awaiting_settle");
        string label = L("agents.settle_all");
        content.Add(Column(Row(Text(label).FontSize(16).Color(Design.Ink)).Height(compact ? 44 : 24)
            .AlignItems(Align.Center).Justify(Justify.Center).Border(1, Design.Input).CornerRadius(9)
            .Hover(style => style.Background(Design.Hover)).Clickable(() => _ = SettleFamily(lead))
            .AccessibleName(label).Enabled(!ViewOnly && pending > 0)).AlignItems(Align.Stretch).Padding(inset, 8));
        var summaries = new List<string>();
        void Summary(string key, int count)
        {
            if (count > 0) summaries.Add(L("agents.summary_" + key + (count == 1 ? "_one" : ""))
                .Replace("%{count}", count.ToString()));
        }
        Summary("approval", active.Count(row => (bool?)BrowserActivity(row)?["waiting_for_approval"] == true));
        Summary("answer", active.Count(row => (bool?)BrowserActivity(row)?["waiting_for_approval"] != true
            && (bool?)BrowserActivity(row)?["waiting_for_input"] == true));
        Summary("running", active.Count(row => Delivery(row) == "running"));
        Summary("unsettled", pending);
        if (summaries.Count > 0) content.Add(Text(string.Join(" · ", summaries)).FontSize(compact ? 14 : 12)
            .LineHeight(compact ? 20 : 16).Color(Design.Muted).Padding(inset, 8));
        foreach (var row in active.OrderBy(row => Delivery(row) switch { "awaiting_settle" => 0, "running" => 1, _ => 2 }))
            content.Add(FamilyThreadRow(row));
        foreach (var remote in remotes) content.Add(remote);
        foreach (var agent in native)
            content.Add(Column(Text((string?)agent["description"] ?? (string?)agent["agent_type"] ?? "").FontWeight(500).Wrap(),
                Text((string?)agent["status"] ?? "").FontSize(12).Color(Design.Muted)).AlignItems(Align.Stretch).Gap(2).Padding(8));
        if (settled.Count > 0)
        {
            content.Add(Row(Design.Icon(RevealSettledAgents ? "chevron-down" : "chevron-right", 12),
                Text(L("agents.settled_count").Replace("%{count}", settled.Count.ToString())).FontSize(12))
                .AlignItems(Align.Center).Gap(6).Foreground(Design.Muted).Clickable(() => RevealSettledAgents = !RevealSettledAgents));
            if (RevealSettledAgents) foreach (var row in settled) content.Add(FamilyThreadRow(row));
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
                foreach (var row in threadBrowserRows) list.Add(SettledThreadRow(row));
                if (canLoadSettled) list.Add(SubtleButton(L("sidebar.show_more"), async ct => await LoadSettledRows(true)));
                return list;
            })).Grow()).AlignItems(Align.Stretch).Gap(8).Padding(12).Grow();
    }
}

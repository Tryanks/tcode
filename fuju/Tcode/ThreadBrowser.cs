using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial long ThreadBrowserRevision { get; set; }
    [State] private partial string SettledSearch { get; set; } = "";
    [State] private partial int FamilyPage { get; set; }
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
        FamilyPage = 0;
        ThreadBrowserRevision++;
    }

    private Node SettledThreadsButton() => SubtleButton(L("sidebar.settled"), async ct =>
    {
        ResetThreadBrowser();
        settledProject = OptionalValue(ProjectFilter);
        SettledSearch = "";
        Page = "settled";
        await LoadSettledRows(false);
    });

    private async Task OpenThreadFamily(string id)
    {
        ResetThreadBrowser();
        familyId = id;
        Page = "family";
        await LoadFamilyRows();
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
        if (request == threadBrowserRequest && Page == "family" && result?["content"] is { } page)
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
        var actions = new List<Node> { Button((string?)meta["title"] ?? id, () => SelectSession(id))
            .ContextMenu(ThreadManagementActions(id).ToArray()).Grow() };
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
        return Column(Row(actions.ToArray()).Gap(5), Text(status).Wrap().Visible(() => status.Length != 0)).Gap(4);
    }

    private Node ThreadBrowserView()
    {
        bool family = Page == "family";
        var nodes = new List<Node>
        {
            Row(Text(L(family ? "agents.title" : "sidebar.settled")).FontSize(23).Grow(),
                Button(L("settings.back"), OpenConversation)),
        };
        if (family)
            nodes.Add(Row(Button(L("control.activity_refresh"), async ct => await LoadFamilyRows()),
                Button(L("agents.settle_all"), async ct => { if (familyId is { } id) await SettleFamily(id); })
                    .Visible(() => !ViewOnly)).Gap(8));
        else nodes.Add(Row(TextField(() => SettledSearch, v => SettledSearch = v).Header(L("sidebar.search")).Grow(),
            Button(L("sidebar.search"), async ct => await LoadSettledRows(false))).Gap(8));
        nodes.Add(ScrollView(Dynamic(() =>
        {
            _ = ThreadBrowserRevision;
            _ = IndexRevision;
            IEnumerable<JsonNode> rows = threadBrowserRows;
            if (family) rows = rows.Skip(FamilyPage * ThreadsPerPage).Take(ThreadsPerPage);
            return Column(rows.Select(m => ThreadBrowserRow(m, family)).ToArray()).Gap(7);
        })).Grow());
        nodes.Add(Dynamic(() =>
        {
            _ = ThreadBrowserRevision;
            if (family) return Row(
                Button(L("settings.archived_prev"), () => FamilyPage--).Enabled(() => FamilyPage > 0),
                Button(L("settings.archived_next"), () => FamilyPage++).Enabled(() => (FamilyPage + 1) * ThreadsPerPage < threadBrowserRows.Count)).Gap(6);
            return Button(L("sidebar.show_more"), async ct => await LoadSettledRows(true)).Visible(() => canLoadSettled);
        }));
        return Column(nodes.ToArray()).AlignItems(Align.Stretch).Gap(8).Padding(12).Grow();
    }
}

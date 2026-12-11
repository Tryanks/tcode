using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial string ProjectFilter { get; set; } = "";
    [State] private partial JsonNode? MessageHits { get; set; }

    private Node Sidebar() => Column(
        Row(Text(L("palette.threads")).FontSize(22).Grow(), SubtleButton(L("hosts.title"), showMachines)),
        TextField(() => Search, v => { Search = v; MessageHits = null; }).Placeholder(L("sidebar.search"))
            .AccessibleName(L("sidebar.search")).TestId("thread-search"),
        Dynamic(() =>
        {
            _ = IndexRevision;
            var options = new List<MenuEntry>
            {
                MenuFlyoutItem(L("sidebar.all_projects"), () => ProjectFilter = "")
            };
            foreach (var p in Projects)
            {
                var id = p["id"]!.ToString();
                options.Add(MenuFlyoutItem(p["name"]!.ToString(), () => ProjectFilter = id));
            }
            if (!ViewOnly && (string?)Scope?["type"] == "full")
                options.Add(MenuFlyoutItem(L("sidebar.add_project"), () => _ = AddProject()));
            return Row(Button(ProjectFilter.Length > 0 && replica.Projects.TryGetValue(ProjectFilter, out var p2)
                ? p2["name"]!.ToString() : L("sidebar.all_projects")).MenuFlyout(options.ToArray()).Grow(),
                SubtleButton("+", NewThread).AccessibleName(L("sidebar.create_thread"))
                    .Enabled(() => { _ = Revision; return !ViewOnly; }).TestId("new-thread")).Gap(6);
        }),
        Show(() => Search.Trim().Length > 0, () => Button(L("palette.messages"), SearchMessages)),
        Show(() => MessageHits?["hits"] is JsonArray { Count: > 0 }, () =>
            ScrollView(Dynamic(() => Column(Replica.Items(MessageHits?["hits"]).Select(hit =>
                (Node)SubtleButton((string?)hit["snippet"] ?? "", () => OpenMessageHit(hit))).ToArray()))).Height(140)),
        List(() => FilteredSessions(), row => row["id"]!.ToString(), ThreadRow).Grow(),
        Row(SubtleButton(L("settings.title"), () => Page = "settings"),
            SubtleButton(L("palette.actions"), () => Page = "palette"))
    ).Gap(8).Padding(12).AlignItems(Align.Stretch);

    private IEnumerable<JsonNode> FilteredSessions()
    {
        _ = IndexRevision;
        var filter = Search.Trim();
        return replica.Sessions.Values.Where(s => s["archived_at"] == null &&
            (ProjectFilter.Length == 0 || (string?)s["project_id"] == ProjectFilter) &&
            ((string?)s["title"] ?? "").Contains(filter, StringComparison.CurrentCultureIgnoreCase))
            .OrderByDescending(s => s["pinned_at"] != null)
            .ThenBy(s => (string?)s["pin_order"], StringComparer.Ordinal)
            .ThenByDescending(s => (long?)s["updated_at"] ?? 0)
            .ThenBy(s => (string?)s["id"], StringComparer.Ordinal).ToArray();
    }

    private Node ThreadRow(JsonNode meta)
    {
        string id = meta["id"]!.ToString();
        string Title()
        {
            _ = IndexRevision;
            return (string?)replica.Sessions.GetValueOrDefault(id)?["title"] ?? L("chat.new_thread");
        }
        JsonObject Args() => SessionFields(id);
        var row = Text(Title).Padding(8).Clickable(() => SelectSession(id)).TestId("thread-" + id);
        if (ViewOnly) return row;
        return row.ContextMenu(
            MenuFlyoutItem(L("sidebar.ctx_export_markdown"), () => _ = ExportThread(id, "markdown")),
            MenuFlyoutItem(L("sidebar.ctx_export_jsonl"), () => _ = ExportThread(id, "jsonl")),
            MenuFlyoutItem(L("sidebar.ctx_mark_unread"), () => Command("mark_session_unread", Args())),
            MenuFlyoutItem(L("sidebar.ctx_rename"), () => _ = EditValue(L("sidebar.ctx_rename"), Title(), title =>
                Command("rename_session", new() { ["session_id"] = id, ["title"] = title }))),
            MenuFlyoutItem(L("sidebar.ctx_fork"), () => _ = SelectResult(SendCommand("fork_thread", new() { ["id"] = id }))),
            MenuFlyoutItem(L(meta["pinned_at"] == null ? "sidebar.pin" : "sidebar.unpin"),
                () => Command(meta["pinned_at"] == null ? "pin_session" : "unpin_session", Args())),
            MenuFlyoutItem(L(meta["settled_at"] == null ? "sidebar.settle" : "sidebar.unsettle"),
                () => Command(meta["settled_at"] == null ? "settle_session" : "unsettle_session", Args())),
            MenuFlyoutItem(L("sidebar.archive"), () => _ = ConfirmSetting(L("sidebar.archive_title"),
                L("sidebar.archive_description").Replace("%{title}", Title()), "sidebar.archive_action",
                () => Command("archive_session", Args()))));
    }

    private Task NewThread()
    {
        if (ProjectFilter.Length != 0 && replica.Projects.TryGetValue(ProjectFilter, out var project))
            return SelectResult(SendCommand("start_draft", new() { ["project_id"] = ProjectFilter, ["cwd"] = (string?)project["root"] }));
        if ((string?)Scope?["type"] == "space" && Projects.FirstOrDefault() is { } shared)
            return SelectResult(SendCommand("start_draft", new() { ["project_id"] = (string?)shared["id"], ["cwd"] = (string?)shared["root"] }));
        return SelectResult(SendCommand("start_scratch_draft"));
    }

    private async Task SearchMessages()
    {
        var query = Search.Trim();
        var result = await Query("search_session_content", new() { ["query"] = query, ["limit"] = 40 });
        if (Search.Trim() == query) MessageHits = result?["content"];
    }
}

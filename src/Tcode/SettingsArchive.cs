using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private const int ArchivedPerPage = 50;
    [State] private partial JsonNode? ArchivePage { get; set; }
    [State] private partial int ArchiveOffset { get; set; }
    [State] private partial string? ArchiveFailure { get; set; }
    private int archiveRequest;

    private async Task<JsonNode?> LoadArchive()
    {
        int request = ++archiveRequest;
        ArchiveFailure = null;
        // The navigation row may unmount as soon as selection changes. The replica belongs to the workspace.
        JsonNode? response = await Query("archived_sessions").ConfigureAwait(false);
        var archive = (string?)response?["type"] == "archived_sessions" ? response["content"] : null;
        if (Unmounted.IsCancellationRequested) return null;
        window.Post(() =>
        {
            if (request != archiveRequest || Unmounted.IsCancellationRequested) return;
            if (archive != null) ArchivePage = archive;
            else if (Page == "settings" && SettingsSection == "settings.archived")
                ArchiveFailure = Error.Length > 0 ? Error : L("remote.state.reconnecting");
        });
        return archive;
    }

    private async Task DeleteArchived()
    {
        if (!HasHostSettings) return;
        int access = threadAccessRevision;
        var archive = await LoadArchive();
        if (!HasHostSettings || access != threadAccessRevision || archive == null) return;
        var archived = Entries(archive["sessions"]).ToArray();
        var ids = archived.Select(m => m["id"]!.ToString()).ToHashSet();
        if (ids.Count == 0) return;
        var rows = Common.Sessions.Values.Concat(archived).ToArray();
        var all = Descendants(rows, ids);
        int others = all.Count - ids.Count;
        var title = L(others > 0 ? "settings.archived_delete_all_tree_title" : "settings.archived_delete_all_title")
            .Replace("%{count}", ids.Count.ToString()).Replace("%{unarchived}", others.ToString());
        var description = L(others > 0 ? "settings.archived_delete_all_tree_description" : "settings.archived_delete_all_description")
            .Replace("%{total}", all.Count.ToString());
        if (!await SettingsAlert(title, description, "settings.delete_permanently", danger: true) ||
            access != threadAccessRevision || !HasHostSettings || Unmounted.IsCancellationRequested) return;
        var fresh = await LoadArchive();
        if (fresh == null || access != threadAccessRevision || !HasHostSettings) return;
        var current = Entries(fresh["sessions"]).ToArray();
        var stillArchived = current.Select(row => Field(row, "id")).ToHashSet();
        ids.IntersectWith(stillArchived);
        if (!Descendants(Common.Sessions.Values.Concat(current), ids).IsSubsetOf(all)) return;
        // One deletion clears every descendant, including unarchived children.
        var covered = new HashSet<string>();
        var parents = rows.Where(m => m["parent_session_id"] != null).ToLookup(m => m["id"]!.ToString());
        foreach (string id in ids)
        {
            var visited = new HashSet<string> { id };
            string? ancestor = id;
            while ((ancestor = parents[ancestor].FirstOrDefault()?["parent_session_id"]?.ToString()) != null && visited.Add(ancestor))
                if (ids.Contains(ancestor)) { covered.Add(id); break; }
        }
        foreach (var id in ids.Except(covered))
        {
            if (!HasHostSettings || access != threadAccessRevision) return;
            if (await SendCommand("delete_session", new() { ["session_id"] = id, ["remove_worktree"] = false }) == null) break;
        }
        await LoadArchive();
    }

    private string ArchiveGroupTitle(string id)
    {
        var project = Common.Projects.GetValueOrDefault(id);
        return id.Length == 0 || Flag(project, "quick_chat") ? L("sidebar.quick_chats") : (string?)project?["name"] ?? id;
    }

    private Node ArchivedSettings() => Dynamic(() =>
    {
        _ = ProjectSectionsRevision;
        var grouped = Entries(ArchivePage?["sessions"]).GroupBy(meta => Field(meta, "project_id"));
        var groups = (string?)Settings?["project_sort"] == "name_asc"
            ? grouped.OrderBy(group => ArchiveGroupTitle(group.Key), StringComparer.OrdinalIgnoreCase)
            : grouped.OrderByDescending(group => group.Max(meta => (long?)meta["updated_at"] ?? 0));
        var items = groups.SelectMany(group => group.OrderByDescending(meta => (long?)meta["archived_at"])
            .ThenBy(meta => Field(meta, "id"), StringComparer.Ordinal)).ToArray();
        var body = Column(SettingsCaption(L("settings.archived_section"))).AlignItems(Align.Stretch).Gap(12);
        if (ArchiveFailure != null)
            body.Add(Column(SettingsEmptyRow(L("settings.archived_failed").Replace("%{error}", ArchiveFailure)),
                Button(L("hosts.local.retry"), () => RunInConversation(LoadArchive)).AlignSelf(Align.Start)).Gap(8));
        if (items.Length == 0)
        {
            if (ArchiveFailure == null)
                body.Add(ArchivePage == null ? SettingsEmptyRow(L("settings.archived_loading")) :
                    Column(Design.Icon("inbox", 24), Text(L("settings.archived_empty"))
                        .FontSize(18).LineHeight(28).FontWeight(600).MaxWidth(280).Color(Design.Ink))
                    .AlignItems(Align.Center).Justify(Justify.Center).Padding(24).Gap(8));
            return body;
        }
        int start = Math.Min(ArchiveOffset, (items.Length - 1) / ArchivedPerPage * ArchivedPerPage);
        int end = Math.Min(items.Length, start + ArchivedPerPage);
        void PageTo(int offset)
        {
            ArchiveOffset = Math.Max(0, offset);
            settingsScroll?.ScrollTo(0, 0, animate: false);
        }
        var range = Text(L("settings.archived_range").Replace("%{from}", (start + 1).ToString())
            .Replace("%{to}", end.ToString()).Replace("%{count}", items.Length.ToString()))
            .FontSize(Design.Compact ? 14 : 12).Color(Design.Muted).TestId("archived-range");
        var controls = Wrap(
            Button(L("settings.archived_prev"), () => PageTo(start - ArchivedPerPage))
                .Enabled(start > 0).TestId("archived-prev"),
            Button(L("settings.archived_next"), () => PageTo(end))
                .Enabled(end < items.Length).TestId("archived-next")).AlignItems(Align.Center).Gap(8);
        if (HasHostSettings) controls.Add(Button(L("settings.archived_delete_all"),
            () => RunInConversation(DeleteArchived)).Foreground(Design.Negative).TestId("archived-delete-all"));
        body.Add(Design.Compact ? Column(range, controls).Gap(8).AlignItems(Align.Stretch)
            : Row(range.Grow(), controls).Gap(8).AlignItems(Align.Center));
        foreach (var group in items[start..end].GroupBy(meta => Field(meta, "project_id")))
        {
            var list = Column().AlignItems(Align.Stretch).TestId("archived-rows-" + group.Key);
            foreach (var meta in group)
            {
                if (!list.Children.IsEmpty) list.Add(SettingsDivider());
                list.Add(ArchivedRow(meta));
            }
            body.Add(Column(SettingsCaption(ArchiveGroupTitle(group.Key)), SettingsCard(list)).AlignItems(Align.Stretch));
        }
        return body;
    });

    private Node ArchivedRow(JsonNode meta)
    {
        string id = Field(meta, "id");
        string title = (string?)meta["title"] ?? id;
        int access = threadAccessRevision;
        async Task Restore()
        {
            if (ViewOnly || access != threadAccessRevision || !Online) return;
            await SendCommand("unarchive_session", SessionFields(id));
            if (access == threadAccessRevision) await LoadArchive();
        }
        string time = L("settings.archived_created").Replace("%{when}", TimeLabel((long?)meta["created_at"] ?? 0));
        if ((long?)meta["archived_at"] is { } archived)
            time = L("settings.archived_at").Replace("%{when}", TimeLabel(archived)) + " · " + time;
        var caption = Column(SettingsBodyText(title), SettingsDetailText(time)).AlignItems(Align.Stretch).Gap(3).MinWidth(0);
        var actions = Wrap().AlignItems(Align.Center).Gap(8);
        if (!ViewOnly) actions.Add(Button(L("settings.unarchive"), () => RunInConversation(Restore))
            .Enabled(() => Online).TestId("unarchive-" + id));
        if (HasHostSettings) actions.Add(Button(L("settings.delete_permanently"), () => RunInConversation(() => DeleteThread(meta)))
            .Foreground(Design.Negative).TestId("delete-perm-" + id));
        Node row = actions.Children.IsEmpty ? caption : Design.Compact
            ? Column(caption, actions).AlignItems(Align.Stretch).Gap(8)
            : Row(caption.Grow(), actions).AlignItems(Align.Center).Gap(8);
        return row.Padding(12, 10).TestId("archived-" + id);
    }
}

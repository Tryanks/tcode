using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private const int ThreadsPerPage = 24;
    private readonly Dictionary<string, JsonNode> browsedThreads = new();
    private readonly HashSet<string> sharedWorktrees = new();
    private readonly HashSet<string> generatingTitles = new();
    private int threadAccessRevision;

    private JsonNode? ThreadMeta(string id)
    {
        var owner = paneOwner ?? this;
        return Common.Sessions.GetValueOrDefault(id) ?? owner.browsedThreads.GetValueOrDefault(id);
    }

    private string ThreadLead(string id)
    {
        var visited = new HashSet<string>(StringComparer.Ordinal);
        while (visited.Add(id) && ThreadMeta(id)?["parent_session_id"] is { } parent) id = parent.ToString();
        return id;
    }

    private void ObserveThreadManagement(string? kind, JsonNode? content)
    {
        if (kind == "scope_snapshot")
        {
            threadAccessRevision++;
            RemoveCard(ThreadUndoKey);
            browsedThreads.Clear();
            sidebarSettledPages.Clear();
            threadBrowserActivity.Clear();
            sharedWorktrees.Clear();
            generatingTitles.Clear();
            ResetThreadBrowser();
        }
        if (kind is "index_snapshot" or "index_summary_replaced")
        {
            sharedWorktrees.Clear();
            sharedWorktrees.UnionWith(Entries(content?["worktree_shared"]).Select(n => n.ToString()));
            generatingTitles.Clear();
            generatingTitles.UnionWith(Entries(content?["title_generating"]).Select(n => n.ToString()));
        }
        if (kind is "index_snapshot" or "index_unchanged")
            foreach (var (project, expanded) in settledOpen)
            {
                if (expanded && (project == "*" || Common.Projects.ContainsKey(project)))
                    _ = FetchSidebarSettled(project == "*" ? null : project);
            }
        if (kind == "index_upsert_session" && content != null) ReconcileThreadUndo(content);
        if (kind == "index_remove_session" && (string?)content?["session_id"] is { } id)
        {
            browsedThreads.Remove(id);
            threadBrowserActivity.Remove(id);
        }
    }

    private IEnumerable<MenuEntry> ThreadManagementActions(string id) =>
        ThreadManagementCommands(id).Select(action => action.MenuEntry());

    private IEnumerable<ThreadAction> ThreadManagementCommands(string id)
    {
        yield return new ThreadAction(L("agents.title"), () => OpenThreadFamily(id));
        if (ViewOnly || ThreadMeta(id) is not { } meta) yield break;
        if (meta["archived_at"] != null)
        {
            yield return new ThreadAction(L("settings.unarchive"), () => Command("unarchive_session", SessionFields(id)));
        }
        else
        {
            if (meta["draft_text"] == null && meta["worktree"] == null && meta["native_subagent"] == null)
                yield return new ThreadAction(L("sidebar.ctx_move_thread"), () => _ = MoveThread(meta));
            if (meta["native_subagent"] == null && meta["draft_text"] == null)
            {
                bool generating = generatingTitles.Contains(id);
                yield return new ThreadAction(L(generating ? "sidebar.ctx_stop_title" : "sidebar.ctx_regenerate_title"),
                    () => Command(generating ? "cancel_title_generation" : "regenerate_session_title", SessionFields(id)));
            }
            if (meta["draft_text"] == null)
            {
                bool auto = meta["auto_settle_disabled_at"] == null;
                yield return new ThreadAction(L("sidebar.ctx_auto_settle") + " · " + L(auto ?
                    "sidebar.ctx_auto_settle_disabled" : "sidebar.ctx_auto_settle_enabled"), () =>
                    Command("set_auto_settle", new() { ["session_id"] = id, ["enabled"] = !auto }));
                yield return new ThreadAction(L("sidebar.archive"), () => _ = ArchiveThread(meta));
            }
        }
        if ((string?)Scope?["type"] == "full")
            yield return new ThreadAction(L("sidebar.ctx_delete"), () => _ = DeleteThread(meta));
    }

    private async Task MoveThread(JsonNode meta)
    {
        PopupNode.Current?.Close();
        await Task.Yield();
        string id = (string)meta["id"]!, title = L("sidebar.move_thread_title");
        string description = L("sidebar.move_thread_confirm").Replace("%{provider}", ProviderTitle((string?)meta["provider"] ?? ""));
        var selected = new Signal<string?>(null);
        var busy = new Signal<bool>(false);
        var failure = new Signal<string>("");
        long access = threadAccessRevision;
        bool open = true;

        await SettingsDialog(title, done =>
        {
            async Task Apply()
            {
                if (busy.Value || selected.Value is not { } target || ViewOnly || access != threadAccessRevision) return;
                busy.Value = true;
                failure.Value = "";
                var result = await SendCommand("move_session", new() { ["session_id"] = id, ["project_id"] = target });
                window.Post(() =>
                {
                    if (!open) return;
                    if (result != null) done(true);
                    else
                    {
                        busy.Value = false;
                        failure.Value = L("sidebar.move_thread_failed").Replace("%{reason}", Error);
                    }
                });
            }

            var list = Column().Gap(2).AlignItems(Align.Stretch).Role(SemanticRole.ListBox).AccessibleName(title);
            foreach (var project in Projects.Where(p => (string?)p["id"] != (string?)meta["project_id"]))
            {
                string target = (string)project["id"]!, name = Field(project, "name"), root = Field(project, "root");
                var row = Column(Text(name).MaxLines(1).FontSize(14), Text(root).MaxLines(1).FontSize(14).Color(Design.Muted))
                    .Padding(8, 4).CornerRadius(8).Role(SemanticRole.ListBoxOption).AccessibleName(name + ": " + root)
                    .Background(() => selected.Value == target ? window.Theme.Get(Design.Active) : Color.Transparent)
                    .Hover(style => style.Background(Design.Hover)).Focusable().Clickable(() => selected.Value = target);
                list.Add(row);
            }
            if (list.Children.Length == 0)
                list.Add(Text(L("sidebar.move_thread_empty")).FontSize(14).LineHeight(20).Wrap().Color(Design.Muted));
            return Column(ScrollView(list).MaxHeight(320), Text(description).FontSize(14).LineHeight(20).Wrap().Color(Design.Muted),
                Show(() => failure.Value.Length > 0, () => Text(() => failure.Value).Wrap().Color(Design.Danger)),
                Row(SubtleButton(L("settings.cancel"), () => done(false)),
                    AccentButton(L("sidebar.move_thread_action"), () => _ = Apply())
                        .Enabled(() => selected.Value != null && !busy.Value && !ViewOnly).TestId("move-thread-apply"))
                    .Gap(8).Justify(Justify.End)).AlignItems(Align.Stretch).Gap(12);
        });
        open = false;
    }

    private async Task ArchiveThread(JsonNode meta)
    {
        int access = threadAccessRevision;
        PopupNode.Current?.Close();
        await Task.Yield();
        string id = (string)meta["id"]!;
        if ((bool?)Settings?["skip_delete_confirmation"] != true &&
            !await Form(L("sidebar.archive_title"), Text(L("sidebar.archive_description")
                .Replace("%{title}", (string?)meta["title"] ?? id)).Wrap(), "sidebar.archive_action", confirmation: true)) return;
        if (!ViewOnly && access == threadAccessRevision && ThreadMeta(id) is { } current && current["archived_at"] == null)
            await ChangeThread("archive_session", current);
    }

    private static HashSet<string> Descendants(IEnumerable<JsonNode> rows, IEnumerable<string> roots)
    {
        var children = rows.Where(m => m["parent_session_id"] != null).ToLookup(m => m["parent_session_id"]!.ToString());
        var seen = new HashSet<string>();
        var remaining = new Queue<string>(roots);
        while (remaining.TryDequeue(out var id))
            if (seen.Add(id))
                foreach (var child in children[id]) remaining.Enqueue(child["id"]!.ToString());
        return seen;
    }

    private async Task DeleteThread(JsonNode meta)
    {
        int access = threadAccessRevision;
        PopupNode.Current?.Close();
        await Task.Yield();
        if (access != threadAccessRevision || ViewOnly || (string?)Scope?["type"] != "full") return;
        string id = (string)meta["id"]!;
        var archive = (await Query("archived_sessions"))?["content"];
        if (archive == null || access != threadAccessRevision) return;
        var all = Common.Sessions.Values.Concat(Entries(archive["sessions"]));
        var shared = sharedWorktrees.Contains(id) || Entries(archive["worktree_shared"]).Any(n => n.ToString() == id);
        if (meta["draft_text"] == null && meta["archived_at"] == null)
        {
            var family = (await Query("thread_family", SessionFields(id)))?["content"];
            if (family == null || access != threadAccessRevision) return;
            all = all.Concat(Entries(family["sessions"]));
            shared |= Entries(family["worktree_shared"]).Any(n => n.ToString() == id);
        }
        int count = Descendants(all, [id]).Count;
        string title = L("sidebar.delete_title").Replace("%{title}", (string?)meta["title"] ?? id);
        string message = count > 1 ? L("sidebar.delete_tree_description").Replace("%{count}", count.ToString()) : L("sidebar.delete_description");
        bool archived = meta["archived_at"] != null;
        if (archived || (bool?)Settings?["skip_delete_confirmation"] != true)
            if (!await SettingsAlert(title, message, archived ? "settings.delete_permanently" : "sidebar.delete_action", danger: true)) return;
        if (archived)
        {
            var fresh = await LoadArchive();
            if (fresh == null || !HasHostSettings || access != threadAccessRevision || !Entries(fresh["sessions"])
                .Any(row => Field(row, "id") == id && JsonNode.DeepEquals(row["archived_at"], meta["archived_at"]))) return;
            shared |= Entries(fresh["worktree_shared"]).Any(node => node.ToString() == id);
        }

        bool remove = false;
        var tree = (!shared ? meta["worktree"] : null) ?? Entries(meta["other_worktrees"]).FirstOrDefault();
        if (tree?["root_project_path"] is { } path)
        {
            remove = await ConfirmAction(this, conversationScope, Unmounted, L("sidebar.worktree_cleanup_keep"),
                L("sidebar.worktree_cleanup_title"),
                L("sidebar.worktree_cleanup_description").Replace("%{path}", path.ToString()),
                L("sidebar.worktree_cleanup_remove"), danger: true);
        }
        if (Unmounted.IsCancellationRequested || access != threadAccessRevision || ViewOnly) return;
        if (!archived && meta["draft_text"] != null && ThreadMeta(id)?["draft_text"] == null) return;
        if (!archived && !remove && count == 1 && !string.IsNullOrWhiteSpace((string?)meta["draft_text"]))
            await ChangeThread("delete_session", meta);
        else
            await SendCommand("delete_session", new() { ["session_id"] = id, ["remove_worktree"] = remove });
        if (Page == "settings" && SettingsSection == "settings.archived") await LoadArchive();
    }
}

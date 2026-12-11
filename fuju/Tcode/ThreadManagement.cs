using System.Text.Json.Nodes;
using Fuju;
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

    private void ObserveThreadManagement(string? kind, JsonNode? content)
    {
        if (kind == "scope_snapshot")
        {
            threadAccessRevision++;
            browsedThreads.Clear();
            sidebarSettledPages.Clear();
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
        if (kind == "index_remove_session" && (string?)content?["session_id"] is { } id) browsedThreads.Remove(id);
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
        var id = (string)meta["id"]!;
        var targets = Projects.Where(p => (string?)p["id"] != (string?)meta["project_id"]).ToArray();
        if (targets.Length == 0) { Error = L("sidebar.move_thread_empty"); return; }
        var project = new Signal<string>((string)targets[0]["id"]!);
        var body = Column(ComboBox(() => project.Value, v => project.Value = v,
            () => targets.Select(m => (string)m["id"]!), v => v, v =>
                targets.FirstOrDefault(p => (string?)p["id"] == v) is { } p ? p["name"] + " · " + p["root"] : v)
            .AccessibleName(L("sidebar.select_project")),
            Text(L("sidebar.move_thread_confirm").Replace("%{provider}", ProviderTitle((string?)meta["provider"] ?? ""))).Wrap()).Gap(8);
        if (await Form(L("sidebar.move_thread_title"), body, "sidebar.move_thread_action") && !ViewOnly)
            await SendCommand("move_session", new() { ["session_id"] = id, ["project_id"] = project.Value });
    }

    private async Task ArchiveThread(JsonNode meta)
    {
        PopupNode.Current?.Close();
        await Task.Yield();
        string id = (string)meta["id"]!;
        if (await Form(L("sidebar.archive_title"), Text(L("sidebar.archive_description")
                .Replace("%{title}", (string?)meta["title"] ?? id)).Wrap(), "sidebar.archive_action", confirmation: true) && !ViewOnly)
            await SendCommand("archive_session", SessionFields(id));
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
        PopupNode.Current?.Close();
        await Task.Yield();
        if (ViewOnly || (string?)Scope?["type"] != "full") return;
        string id = (string)meta["id"]!;
        int access = threadAccessRevision;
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
        if (meta["archived_at"] != null || (bool?)Settings?["skip_delete_confirmation"] != true)
            if (!await Form(title, Text(message).Wrap(), "sidebar.delete_action")) return;

        bool remove = false;
        var tree = (!shared ? meta["worktree"] : null) ?? Entries(meta["other_worktrees"]).FirstOrDefault();
        if (tree?["root_project_path"] is { } path)
        {
            var choice = await Dialog.Show(this, new ContentDialog
            {
                Title = L("sidebar.worktree_cleanup_title"), Content = () => Text(L("sidebar.worktree_cleanup_description")
                    .Replace("%{path}", path.ToString())).Wrap(),
                PrimaryButtonText = L("sidebar.worktree_cleanup_keep"), SecondaryButtonText = L("sidebar.worktree_cleanup_remove"),
                CloseButtonText = L("settings.cancel")
            });
            if (choice != ContentDialogResult.Primary && choice != ContentDialogResult.Secondary) return;
            remove = choice == ContentDialogResult.Secondary;
        }
        if (access != threadAccessRevision || ViewOnly) return;
        await SendCommand("delete_session", new() { ["session_id"] = id, ["remove_worktree"] = remove });
        if (Page == "settings" && SettingsSection == "settings.archived") await LoadArchive();
    }
}

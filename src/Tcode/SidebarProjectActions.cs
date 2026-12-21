using System.Diagnostics;
using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private MenuEntry[] ProjectActions(JsonNode project)
    {
        string id = (string)project["id"]!, name = (string)project["name"]!, root = (string)project["root"]!;
        var entries = new List<MenuEntry>();
        if (!ViewOnly && (string?)Scope?["type"] == "full")
        {
            entries.Add(MenuFlyoutItem(L("project_icon.title"), () => _ = ChooseProjectIcon(id, root)));
            entries.Add(MenuFlyoutItem(L("sidebar.change_project_root"), () => _ = ChangeProjectRoot(project)));
            if (canMoveProjects || MovingProject(id) != null)
                entries.Add(MenuFlyoutItem(L(MovingProject(id) == null ? "machines.move.menu_item" : "machines.move.show_move"), () => MoveProjectToMachine(id, name)));
            entries.Add(MenuFlyoutItem(L("sidebar.project_thread_rules"), () => _ = EditProjectThreadRules(project)));
        }
        if (!ViewOnly)
        {
            IEnumerable<string> Threads()
            {
                _ = IndexRevision;
                return Common.Sessions.Values.Where(m => (string?)m["project_id"] == id && m["archived_at"] == null)
                    .Select(m => (string)m["id"]!);
            }
            entries.Add(MenuFlyoutItem(L("sidebar.archive_all"), () => _ = ArchiveProjectThreads(Threads().ToList()),
                isEnabled: () => Threads().Any()));
            if ((string?)Scope?["type"] == "full")
                entries.Add(TcodeFluentDesign.DestructiveItem(L("sidebar.remove_project"), () => _ = RemoveProject(project)));
        }
        if (IsLocalHost)
            entries.Add(MenuFlyoutItem(L("sidebar.reveal_project"), () => RevealProject(root), isEnabled: () => Directory.Exists(root)));
        if (!ViewOnly && (string?)Scope?["type"] == "full" && CanManageHosting)
        {
            foreach (var (spaceId, spaceName) in shareTargets ?? [])
            {
                entries.Add(ToggleMenuFlyoutItem(L("spaces.share.to").Replace("%{name}", spaceName),
                    () => Entries(HostedSpace(spaceId)?["project_ids"]).Any(value => (string?)value == id),
                    _ => ToggleProjectShare(spaceId, id)));
            }
            entries.Add(MenuFlyoutItem(L("spaces.share.new"), () => _ = ShareInNewSpace(id)));
        }
        return entries.ToArray();
    }

    private void ToggleProjectShare(string spaceId, string projectId)
    {
        var current = Entries(Hosting?["spaces"]).FirstOrDefault(p => (string?)p["id"] == spaceId);
        if (current == null || ViewOnly || (string?)Scope?["type"] != "full" || !CanManageHosting) return;
        var ids = Entries(current["project_ids"]).Select(v => v.ToString()).ToHashSet();
        if (!ids.Remove(projectId)) ids.Add(projectId);
        _ = ChangeHosting("set_projects", new JsonObject { ["id"] = spaceId,
            ["project_ids"] = new JsonArray(ids.Select(p => (JsonNode?)JsonValue.Create(p)).ToArray()) }, "spaces");
    }

    private async Task ArchiveProjectThreads(IReadOnlyList<string> ids)
    {
        int access = threadAccessRevision;
        if (!await Form(L("sidebar.archive_all_title"),
            Text(L("sidebar.archive_all_description").Replace("%{count}", ids.Count.ToString())).Wrap(), "sidebar.archive_all_action")) return;
        foreach (var id in ids)
        {
            if (ViewOnly || access != threadAccessRevision) break;
            if (Common.Sessions.GetValueOrDefault(id) is { } meta && meta["archived_at"] == null)
                await ChangeThread("archive_session", meta);
        }
    }

    private void RevealProject(string root)
    {
#if !TCODE_BROWSER && !ANDROID && !IOS
        if (!IsLocalHost || !Directory.Exists(root)) return;
        var start = new ProcessStartInfo(OperatingSystem.IsMacOS() ? "open" : OperatingSystem.IsWindows() ? "explorer.exe" : "xdg-open")
            { UseShellExecute = false };
        start.ArgumentList.Add(Path.GetFullPath(root));
        try { using var process = Process.Start(start); }
        catch (Exception error) { Error = error.Message; }
#endif
    }

    private Task ShareInNewSpace(string project) => OpenHostingForm(HostingForm.CreateSpace, project);
}

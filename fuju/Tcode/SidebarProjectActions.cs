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
            if (Entries(Hosting?["group"]?["machines"]).Any(m => (bool?)m["this_machine"] != true))
                entries.Add(MenuFlyoutItem(L("machines.move.menu_item"), () => _ = MoveProjectToMachine(id, name)));
            entries.Add(MenuFlyoutItem(L("sidebar.project_thread_rules"), () => _ = EditProjectThreadRules(project)));
        }
        if (!ViewOnly)
        {
            var ids = Common.Sessions.Values.Where(m => (string?)m["project_id"] == id && m["archived_at"] == null)
                .Select(m => (string)m["id"]!).ToList();
            entries.Add(MenuFlyoutItem(L("sidebar.archive_all"), () => _ = ArchiveProjectThreads(ids), isEnabled: () => ids.Count > 0));
            if ((string?)Scope?["type"] == "full")
                entries.Add(TcodeFluentDesign.DestructiveItem(L("sidebar.remove_project"), () => _ = RemoveProject(project)));
        }
        if (IsLocalHost)
            entries.Add(MenuFlyoutItem(L("sidebar.reveal_project"), () => RevealProject(root), isEnabled: () => Directory.Exists(root)));
        if (!ViewOnly && (string?)Scope?["type"] == "full" && CanManageHosting)
        {
            foreach (var space in Entries(Hosting?["spaces"]))
            {
                string spaceId = (string)space["id"]!, spaceName = (string)space["name"]!;
                entries.Add(MenuFlyoutItem(L("spaces.share.to").Replace("%{name}", spaceName), () => ToggleProjectShare(spaceId, id)));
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
        if (!await Form(L("sidebar.archive_all_title"),
            Text(L("sidebar.archive_all_description").Replace("%{count}", ids.Count.ToString())).Wrap(), "sidebar.archive_all_action")) return;
        foreach (var id in ids)
            await SendCommand("archive_session", SessionFields(id));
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

    private async Task ShareInNewSpace(string project)
    {
        var name = TextField().Placeholder(L("spaces.create.placeholder"));
        if (!await Form(L("spaces.create.share_title"), name, "spaces.create.action") || OptionalValue(name.Text) is not { } label) return;
        var response = await Query("hosting", new() { ["action"] = SettingsTag("spaces", SettingsTag("create", new JsonObject { ["name"] = label })) });
        if ((string?)response?["content"]?["created_space_id"] is { } space)
            await ChangeHosting("set_projects", new JsonObject { ["id"] = space, ["project_ids"] = new JsonArray(JsonValue.Create(project)) }, "spaces");
    }
}

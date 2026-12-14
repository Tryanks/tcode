using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private JsonNode? projectMoves;

    private Node ProjectSettings() => Column(
        Button(L("sidebar.add_project"), async ct => await AddProject()),
        Button(L("sidebar.action_create"), async ct => await CreateProjectFolder()),
        DataSettings(ProjectMoveRows),
        DataSettings(() => Projects.Where(p => p["quick_chat"]?.GetValue<bool>() != true).Select(ProjectCard))
    ).Gap(12);

    private Task AddProject() => new ProjectChooser(this).Open();

    private async Task CreateProjectFolder()
    {
        var name = TextField().Header(L("sidebar.add_project"));
        var parent = TextField().Header(L("project_icon.parent"))
            .Placeholder(ReadSetting("new_project_dir")?.ToString() ?? "~/TcodeProjects");
        if (await Form(L("sidebar.action_create"), Column(name, parent).Gap(8), "sidebar.action_create")
            && OptionalValue(name.Text) is { } projectName)
            Command("create_new_project", new() { ["name"] = projectName, ["parent"] = OptionalValue(parent.Text) });
    }

    private Node ProjectCard(JsonNode project)
    {
        string id = project["id"]!.ToString();
        string name = project["name"]!.ToString();
        string root = project["root"]!.ToString();
        return Column(Text(name).FontSize(18), Text(root).Wrap(),
            Button(L("project_icon.title"), async ct => await ChooseProjectIcon(id, root)),
            Row(Button(L("sidebar.change_project_root"), async ct => await ChangeProjectRoot(project)),
                Button(L("sidebar.remove_project"), async ct => await RemoveProject(project))).Gap(8),
            Show(() => Entries(Hosting?["group"]?["machines"]).Any(m => (bool?)m["this_machine"] != true), () =>
                Button(L("machines.move.menu_item"), async ct => await MoveProjectToMachine(id, name)))).Gap(4);
    }

    private Task RemoveProject(JsonNode project)
    {
        string id = (string)project["id"]!;
        var count = Common.Sessions.Values.Count(row => (string?)row["project_id"] == id);
        return ConfirmSetting(L("sidebar.remove_project_title").Replace("%{project}", (string)project["name"]!),
            L("sidebar.remove_project_description").Replace("%{count}", count.ToString()),
            "sidebar.remove_project_action", () => Command("delete_project", new() { ["project_id"] = id }));
    }

    private async Task MoveProjectToMachine(string projectId, string name)
    {
        var machines = Entries(Hosting?["group"]?["machines"]).Where(m => (bool?)m["this_machine"] != true).ToList();
        if (machines.Count == 0) return;
        var target = new Signal<JsonNode>(machines[0]);
        var picker = ComboBox(() => target.Value, v => target.Value = v, () => machines,
            m => (string)m["id"]!, m => (string?)(m["label"] ?? m["name"]) ?? "").AccessibleName(L("machines.move.machines"));
        string title = L("machines.move.title").Replace("%{project}", name);
        if (!await Form(title, picker, "machines.move.show_move")) return;
        string machine = (string)target.Value["id"]!;
        var preview = await Query("project_move_preview", new() { ["project_id"] = projectId, ["machine"] = machine });
        if (preview?["content"] is not { } info) return;
        var blockers = Entries(info["blockers"]).Select(b => (string?)b["type"] ?? "").ToList();
        if (blockers.Count > 0) { Error = string.Join(", ", blockers); return; }
        var root = TextField((string?)info["default_root"] ?? "").Header(L("machines.move.location"));
        var include = new Signal<bool>(false);
        var files = Entries(info["ignored_files"]).Select(n => n.ToString()).ToArray();
        Node body = Column(Text(name + " · " + DiskSize(info["bytes"])), root,
            Text(L("machines.move.threads_count").Replace("%{count}", info["threads"]?.ToString() ?? "0")),
            Show(() => files.Length > 0, () => Column(Text(string.Join("\n", files)).Wrap(),
                CheckBox(L("machines.move.ignored_include").Replace("%{count}", files.Length.ToString()),
                    () => include.Value, v => include.Value = v)))).Gap(8);
        if (await Form(title, body, "machines.move.menu_item") && OptionalValue(root.Text) is { } newRoot)
            Command("move_project", new() { ["project_id"] = projectId, ["machine"] = machine,
                ["root"] = newRoot, ["include_ignored"] = include.Value });
    }
}

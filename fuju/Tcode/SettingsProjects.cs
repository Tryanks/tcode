using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial JsonNode? ArchivePage { get; set; }

    private Node ProjectSettings() => Column(
        Button(L("sidebar.add_project"), async ct => await AddProject()),
        Button(L("sidebar.action_create"), async ct => await CreateProjectFolder()),
        DataSettings(() => Projects.Where(p => p["quick_chat"]?.GetValue<bool>() != true).Select(ProjectCard))
    ).Gap(12);

    private async Task AddProject()
    {
        var current = new Signal<string>("");
        var listing = new Signal<JsonNode?>(null);
        var recents = new Signal<JsonNode?>(null);
        var import = new Signal<JsonNode?>(null);
        long request = 0;
        async Task Browse(string dir)
        {
            long mine = ++request;
            var result = await Query("browse_directories", new() { ["path"] = dir });
            if (mine != request || result?["content"] is not { } folders) return;
            listing.Value = folders;
            current.Value = (string?)folders["directory"] ?? dir;
            import.Value = null;
        }
        string start = (string?)ReadSetting("project_start") switch
        {
            "custom" => (string?)ReadSetting("project_start_custom") ?? "~",
            "new_project_dir" => (string?)ReadSetting("new_project_dir") ?? "~/TcodeProjects",
            _ => "~"
        };
        _ = Browse(start);
        Node FolderList()
        {
            var folders = listing.Value;
            string path = (string?)folders?["directory"] ?? start;
            char separator = path.Contains('\\') && !path.Contains('/') ? '\\' : '/';
            var nodes = new List<Node>();
            if ((string?)folders?["parent"] is { } parent) nodes.Add(Button("..", async ct => await Browse(parent)).AccessibleName(L("project_icon.parent")));
            foreach (var folder in Entries(folders?["entries"]))
            {
                string child = folder.ToString();
                nodes.Add(SubtleButton(child, async ct => await Browse(path.TrimEnd('/', '\\') + separator + child)));
            }
            return Column(nodes.ToArray()).Gap(3);
        }
        var pathBox = TextField(() => current.Value, v =>
        {
            request++;
            current.Value = v;
            import.Value = null;
        }).Header(L("sidebar.select_project")).Placeholder(L("sidebar.path_placeholder"));
        var dialog = Column(pathBox, Button(L("sidebar.browse"), async ct => await Browse(current.Value)),
            ScrollView(Dynamic(FolderList)).Height(150),
            Button(L("sidebar.recent_activity"), async ct =>
            {
                var result = await Query("scan_external_history");
                recents.Value = result?["content"];
            }),
            ScrollView(Dynamic(() => Column(Entries(recents.Value?["dirs"]).Select(entry =>
                Button(entry["path"]!.ToString(), () =>
                {
                    request++;
                    current.Value = entry["path"]!.ToString();
                    import.Value = entry["threads"];
                })).ToArray()).Gap(3))).Height(90),
            Show(() => import.Value != null, () => Text(() => L("sidebar.recent_import_count")
                .Replace("%{count}", Entries(import.Value).Count().ToString())))).Gap(6);
        if (await Form(L("sidebar.add_project"), dialog, "sidebar.action_add"))
        {
            if (OptionalValue(current.Value) is not { } root)
            {
                Error = L("sidebar.path_required");
                return;
            }
            string? existing = Projects.FirstOrDefault(p => (string?)p["root"] == root)?["id"]?.ToString();
            string? id = existing;
            if (id == null)
            {
                var reply = await SendCommand("create_project", new() { ["root"] = root });
                id = (string?)reply?["content"];
            }
            if (id != null && import.Value is JsonArray { Count: > 0 } threads)
                Command("start_external_import", new() { ["project_id"] = id, ["threads"] = threads.DeepClone() });
        }
        request++;

    }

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
            Row(Button(L("sidebar.change_project_root"), async ct =>
            {
                var path = TextField(root).Header(L("sidebar.select_project"));
                var move = new Signal<bool>(false);
                if (await Form(L("sidebar.change_project_root_title").Replace("%{project}", name),
                    Column(path, ToggleSwitch(L("sidebar.change_project_root_move"), () => move.Value, v => move.Value = v))
                    .Gap(8), "sidebar.change_project_root_action") && OptionalValue(path.Text) is { } newRoot)
                    Command("set_project_root", new() { ["project_id"] = id, ["root"] = newRoot, ["move_files"] = move.Value });
            }), Button(L("sidebar.remove_project"), async ct =>
                await ConfirmSetting(L("sidebar.remove_project_title").Replace("%{project}", name), root,
                    "sidebar.remove_project_action", () => Command("delete_project", new() { ["project_id"] = id })))
            ).Gap(8),
            Show(() => Entries(Hosting?["group"]?["machines"]).Any(m => (bool?)m["this_machine"] != true), () =>
                Button(L("machines.move.menu_item"), async ct => await MoveProjectToMachine(id, name)))).Gap(4);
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

    private async Task LoadArchive()
    {
        JsonNode? response = await Query("archived_sessions");
        if (response?["type"]?.ToString() == "archived_sessions")
            ArchivePage = response["content"];
    }

    private Node ArchivedSettings() => Column(
        Button(L("settings.archived"), async ct => await LoadArchive()),
        Dynamic(() =>
        {
            var items = Entries(ArchivePage?["sessions"]).ToList();
            if (items.Count == 0) return Text(ArchivePage == null ? "" : L("settings.archived_empty"));
            return Column(items.Select(s =>
            {
                string id = s["id"]!.ToString();
                string title = s["title"]!.ToString();
                return Row(Text(title).Wrap().Grow(), Button(L("settings.unarchive"), async ct =>
                {
                    await SendCommand("unarchive_session", new() { ["session_id"] = id });
                    await LoadArchive();
                }), Button(L("settings.delete_permanently"), async ct =>
                {
                    await ConfirmSetting(L("settings.delete_permanently"), title, "settings.delete_permanently", () =>
                    {
                        Command("delete_session", new() { ["session_id"] = id, ["remove_worktree"] = false });
                        ArchivePage = null;
                    });
                })).Gap(8);
            }).ToArray()).Gap(6);
        })
    ).Gap(12);
}

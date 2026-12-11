using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial JsonNode? ArchivePage { get; set; }
    [State] private partial int ArchiveOffset { get; set; }
    [State] private partial string? ArchiveFailure { get; set; }
    private int archiveRequest;
    private JsonNode? projectMoves;

    private Node ProjectSettings() => Column(
        Button(L("sidebar.add_project"), async ct => await AddProject()),
        Button(L("sidebar.action_create"), async ct => await CreateProjectFolder()),
        DataSettings(ProjectMoveRows),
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
            Button(L("project_icon.title"), async ct => await ChooseProjectIcon(id, root)),
            Row(Button(L("sidebar.change_project_root"), async ct => await ChangeProjectRoot(project)),
                Button(L("sidebar.remove_project"), async ct => await RemoveProject(project))).Gap(8),
            Show(() => Entries(Hosting?["group"]?["machines"]).Any(m => (bool?)m["this_machine"] != true), () =>
                Button(L("machines.move.menu_item"), async ct => await MoveProjectToMachine(id, name)))).Gap(4);
    }

    private async Task ChangeProjectRoot(JsonNode project)
    {
        var path = TextField((string)project["root"]!).Header(L("sidebar.select_project"));
        var move = new Signal<bool>(false);
        if (await Form(L("sidebar.change_project_root_title").Replace("%{project}", (string)project["name"]!),
            Column(path, ToggleSwitch(L("sidebar.change_project_root_move"), () => move.Value, v => move.Value = v))
            .Gap(8), "sidebar.change_project_root_action") && OptionalValue(path.Text) is { } newRoot)
            Command("set_project_root", new() { ["project_id"] = (string)project["id"]!, ["root"] = newRoot, ["move_files"] = move.Value });
    }

    private Task RemoveProject(JsonNode project)
    {
        string id = (string)project["id"]!;
        var count = Common.Sessions.Values.Count(row => (string?)row["project_id"] == id);
        return ConfirmSetting(L("sidebar.remove_project_title").Replace("%{project}", (string)project["name"]!),
            L("sidebar.remove_project_description").Replace("%{count}", count.ToString()),
            "sidebar.remove_project_action", () => Command("delete_project", new() { ["project_id"] = id }));
    }

    private async Task ChooseProjectIcon(string project, string root)
    {
        var listing = new Signal<JsonNode?>(null);
        var selected = new Signal<string>("");
        var directory = new Signal<string>(root);
        int asked = 0;
        async Task Browse(string path)
        {
            int generation = ++asked;
            var result = await Query("browse_icon_images", new() { ["directory"] = path });
            if (generation != asked || result?["content"] is not { } files) return;
            listing.Value = files;
            directory.Value = (string?)files["directory"] ?? path;
            selected.Value = "";
        }
        _ = Browse(root);
        var body = Column(TextField(() => directory.Value, v => { asked++; directory.Value = v; })
            .Header(L("project_icon.folder")), Button(L("project_icon.go"), async ct => await Browse(directory.Value)),
            ScrollView(Dynamic(() =>
            {
                var rows = new List<Node>();
                if ((string?)listing.Value?["parent"] is { } parent)
                    rows.Add(Button("..", async ct => await Browse(parent)).AccessibleName(L("project_icon.parent")));
                foreach (var item in Entries(listing.Value?["entries"]))
                {
                    string path = (string)item["path"]!;
                    string title = (string?)item["name"] ?? path;
                    if ((bool?)item["is_dir"] == true) rows.Add(SubtleButton(title, async ct => await Browse(path)));
                    else rows.Add(ToggleButton(title, () => selected.Value == path, v => selected.Value = v ? path : ""));
                }
                return Column(rows.ToArray()).Gap(4);
            })).Height(220)).Gap(6);
        var choice = await Dialog.Show(this, new ContentDialog
        {
            Title = L("project_icon.title"), Content = () => body,
            PrimaryButtonText = L("project_icon.choose"), IsPrimaryButtonEnabled = () => selected.Value.Length > 0,
            SecondaryButtonText = L("project_icon.default"), CloseButtonText = L("settings.cancel")
        });
        asked++;
        if (choice == ContentDialogResult.Secondary) Command("set_project_icon", new() { ["project_id"] = project, ["png"] = null });
        if (choice != ContentDialogResult.Primary) return;
        var result = await Query("read_icon_image", new() { ["path"] = selected.Value });
        if ((string?)result?["type"] != "file_bytes" || (string?)result["content"] is not { } image) return;
        var png = new JsonArray(Convert.FromBase64String(image).Select(b => (JsonNode?)JsonValue.Create(b)).ToArray());
        Command("set_project_icon", new() { ["project_id"] = project, ["png"] = png });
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
                ArchiveFailure = L("settings.archived_failed").Replace("%{error}", Error.Length > 0 ? Error : L("remote.state.reconnecting"));
        });
        return archive;
    }

    private async Task DeleteArchived()
    {
        int access = threadAccessRevision;
        var archive = await LoadArchive();
        if (ViewOnly || access != threadAccessRevision || archive == null) return;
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
        if (!await Form(title, Text(description).Wrap(), "settings.delete_permanently") || access != threadAccessRevision) return;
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
            if (ViewOnly || access != threadAccessRevision) return;
            if (await SendCommand("delete_session", new() { ["session_id"] = id, ["remove_worktree"] = false }) == null) break;
        }
        await LoadArchive();
    }

    private Node ArchivedSettings() => Dynamic(() =>
    {
        var items = Entries(ArchivePage?["sessions"])
            .OrderByDescending(s => (long?)s["archived_at"]).ThenBy(s => (string?)s["id"], StringComparer.Ordinal).ToArray();
        var nodes = new List<Node>();
        if (items.Length == 0)
        {
            Node status = ArchiveFailure != null ? SettingsEmptyRow(L("settings.archived_failed").Replace("%{error}", ArchiveFailure)) :
                ArchivePage == null ? SettingsEmptyRow(L("settings.archived_loading")) :
                Column(Design.Icon("inbox", 24).Foreground(Design.Muted), Text(L("settings.archived_empty"))
                        .FontSize(18).LineHeight(28).FontWeight(600).MaxWidth(280).Color(Design.Ink))
                    .AlignItems(Align.Center).Justify(Justify.Center).Padding(24).Gap(8);
            return Column(SettingsCaption(L("settings.archived_section")), status).AlignItems(Align.Stretch).Gap(24);
        }
        else
        {
            int start = Math.Min(ArchiveOffset, (items.Length - 1) / ThreadsPerPage * ThreadsPerPage);
            int end = Math.Min(items.Length, start + ThreadsPerPage);
            nodes.Add(Text(L("settings.archived_range").Replace("%{from}", (start + 1).ToString()).Replace("%{to}", end.ToString())
                .Replace("%{count}", items.Length.ToString())));
            nodes.Add(Row(Button(L("settings.archived_prev"), () => ArchiveOffset = start - ThreadsPerPage).Enabled(() => start > 0),
                Button(L("settings.archived_next"), () => ArchiveOffset = end).Enabled(() => end < items.Length),
                Button(L("settings.archived_delete_all"), async ct => await DeleteArchived())).Gap(6));
            foreach (var meta in items[start..end])
            {
                string id = meta["id"]!.ToString();
                nodes.Add(Row(Text(meta["title"]!.ToString()).Wrap().Grow(), Button(L("settings.unarchive"), async ct =>
                {
                    await SendCommand("unarchive_session", SessionFields(id));
                    await LoadArchive();
                }), Button(L("settings.delete_permanently"), async ct => await DeleteThread(meta))).Gap(8));
            }
        }
        return SettingGroup("settings.archived_section", Column(nodes.ToArray()).AlignItems(Align.Stretch).Gap(8).Padding(12));
    });
}

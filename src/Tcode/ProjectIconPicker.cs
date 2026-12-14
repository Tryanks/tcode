using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Imaging;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Task ChooseProjectIcon(string project, string root)
    {
        if (connection is not { } client || !Current(client)) return Task.CompletedTask;
        var saving = new Signal<bool>(false);
        var directory = new Signal<string>(root);
        var filter = new Signal<string>("");
        var files = new Signal<JsonNode?>(null);
        var selected = new Signal<JsonNode?>(null);
        var error = new Signal<string>("");
        var loading = new Signal<bool>(true);
        var thumbnails = new Dictionary<string, Signal<ImageSource?>>(StringComparer.Ordinal);
        var cancel = Unmounted;
        int generation = 0;

        async Task Browse(string path)
        {
            if (saving.Value) return;
            int requested = ++generation;
            loading.Value = true;
            selected.Value = null;
            files.Value = null;
            filter.Value = error.Value = "";
            directory.Value = path;
            thumbnails.Clear();
            JsonNode? result = null;
            string? failure = null;
            try
            {
                var response = await client.RequestAsync("query", "browse_icon_images",
                    new JsonObject { ["directory"] = path }, cancel).ConfigureAwait(false);
                result = response?["content"];
                if (result?["entries"] == null) failure = L("project_icon.load_failed");
            }
            catch (OperationCanceledException) when (cancel.IsCancellationRequested) { return; }
            catch (Exception ex) { failure = ex.Message; }
            window.Post(() =>
            {
                if (cancel.IsCancellationRequested || requested != generation) return;
                loading.Value = false;
                if (failure != null) error.Value = failure;
                else { directory.Value = (string?)result?["directory"] ?? path; files.Value = result; }
            });
        }

        async Task<byte[]> ReadPng(string path)
        {
            var response = await client.RequestAsync("query", "read_icon_image", new JsonObject { ["path"] = path }, cancel)
                .ConfigureAwait(false);
            return (string?)response?["content"] is { } bytes && (string?)response["type"] == "file_bytes"
                ? Convert.FromBase64String(bytes) : throw new IOException(L("project_icon.load_failed"));
        }

        async Task Thumbnail(string path, Signal<ImageSource?> dest)
        {
            try
            {
                var image = ImageSource.FromBytes(await ReadPng(path).ConfigureAwait(false));
                window.Post(() =>
                {
                    if (!cancel.IsCancellationRequested && thumbnails.GetValueOrDefault(path) == dest) dest.Value = image;
                });
            }
            catch (Exception ex) when (ex is IOException or OperationCanceledException or InvalidOperationException or FormatException)
            {
                // A broken or unsupported file retains the image placeholder.
            }
        }

        Node Tile(JsonNode item)
        {
            string path = (string)item["path"]!;
            string name = (string?)item["name"] ?? path;
            bool folder = (bool?)item["is_dir"] == true;
            Node preview;
            if (folder) preview = Design.Icon("folder", 32).Foreground(Design.Muted);
            else
            {
                if (!thumbnails.TryGetValue(path, out var source))
                {
                    thumbnails[path] = source = new(null);
                    _ = Thumbnail(path, source);
                }
                preview = Show(() => source.Value != null, () => Image(() => source.Value!).Width(64).Height(64),
                    () => Design.Icon("image", 28));
            }
            bool Chosen() => (string?)selected.Value?["path"] == path;
            return Column(Row(preview).Height(68).Justify(Justify.Center).AlignItems(Align.Center),
                    Text(name).FontSize(12).LineHeight(16).Color(Design.Muted).MaxLines(1))
                .AlignItems(Align.Stretch).Justify(Justify.Center).Gap(4).Padding(8).Width(96).Height(108)
                .CornerRadius(10).Border(1, () => window.Theme.Get(Chosen() ? Design.Blue : Design.Border))
                .Background(() => window.Theme.Get(Chosen() ? Design.Active : Design.Canvas))
                .Hover(style => style.Background(Design.Hover)).Focusable().Role(SemanticRole.Button)
                .AccessibleName(name).Clickable(() =>
                {
                    if (saving.Value) return;
                    if (folder) _ = Browse(path);
                    else { selected.Value = item; error.Value = ""; }
                });
        }

        return SettingsDialog(L("project_icon.title"), close =>
        {
            cancel = Fuju.Scope.Current!.CancellationToken;
            var metadata = Projects.FirstOrDefault(p => (string?)p["id"] == project);
            string machine = IsLocalHost ? L("project_icon.this_machine") :
                HostLabel?.Invoke() ?? (string?)Hosting?["host_name"] ?? L("project_icon.this_machine");
            var path = CollaborationField(TextField(() => directory.Value, v => directory.Value = v)
                .AccessibleName(L("project_icon.folder")).ClearButton(false), 1, 1)
                .Grow().Enabled(() => !saving.Value);
            path.OnKeyDown(e => { if (e.Key == Key.Enter) { e.Handled = true; _ = Browse(directory.Value); } });
            var search = CollaborationField(TextField(() => filter.Value, v => filter.Value = v)
                .Placeholder(L("project_icon.search")).AccessibleName(L("project_icon.search")).ClearButton(false), 1, 1);

            async Task Save(string? newPath)
            {
                if (saving.Value || !Current(client)) return;
                saving.Value = true;
                error.Value = "";
                string? failure = null;
                try
                {
                    JsonArray? png = null;
                    if (newPath != null)
                    {
                        byte[] bytes = await ReadPng(newPath).ConfigureAwait(false);
                        png = new JsonArray(bytes.Select(b => (JsonNode?)JsonValue.Create(b)).ToArray());
                    }
                    await client.RequestAsync("command", "set_project_icon",
                        new JsonObject { ["project_id"] = project, ["png"] = png }, cancel).ConfigureAwait(false);
                }
                catch (OperationCanceledException) when (cancel.IsCancellationRequested) { return; }
                catch (Exception ex) { failure = ex.Message; }
                window.Post(() =>
                {
                    if (cancel.IsCancellationRequested) return;
                    saving.Value = false;
                    if (failure == null) close(true);
                    else error.Value = failure;
                });
            }

            int columns = Math.Max(1, (int)((Math.Min(640, window.Size.Width - (Design.Compact ? 24 : 48)) - 34 + 8) / 104));
            float height = Math.Clamp(window.Size.Height * .9f - 360, 48, 320);
            var grid = Dynamic(() =>
            {
                var entries = Entries(files.Value?["entries"]).Where(item =>
                    ToolString(item, "name").Contains(filter.Value, StringComparison.OrdinalIgnoreCase)).ToArray();
                if (entries.Length == 0) return Column(Text(L(loading.Value ? "project_icon.loading" : "project_icon.empty"))
                    .Color(Design.Muted).FontSize(14)).Padding(12);
                var rows = entries.Chunk(columns).ToArray();
                return List(() => rows, row => ToolString(row[0], "path"),
                    row => Row(row.Select(Tile).ToArray()).Gap(8).AlignItems(Align.Start).Height(116)).Height(height);
            }).Height(height);
            _ = Browse(root);
            var home = Design.IconButton("folder", L("project_icon.project_folder"), () => _ = Browse(root), 16, 32);
            var up = Design.IconButton("arrow-up", L("project_icon.parent"), () =>
            {
                if ((string?)files.Value?["parent"] is { } parent) _ = Browse(parent);
            }, 16, 32).Enabled(() => !saving.Value && files.Value?["parent"] != null);
            return Column(Row(ProjectArtwork(metadata, 32), Column(Text((string?)metadata?["name"] ?? root).FontSize(14)
                            .LineHeight(20), Text(machine).FontSize(12).LineHeight(16).Color(Design.Muted)))
                        .AlignItems(Align.Center).Gap(8),
                    Row(home.Enabled(() => !saving.Value), up, path, AlertButton(L("project_icon.go"),
                            () => _ = Browse(directory.Value)).Enabled(() => !saving.Value)).AlignItems(Align.Center).Gap(8),
                    search, grid,
                    Show(() => error.Value.Length > 0, () => Text(() => error.Value).Wrap().Color(Design.Negative).FontSize(12)),
                    Text(() => (string?)selected.Value?["name"] ?? L("project_icon.hint")).FontSize(12).LineHeight(16).Color(Design.Muted),
                    Row(Row(Text(L("project_icon.default")).FontSize(16)).Padding(12, 0).Height(32).AlignItems(Align.Center)
                            .Role(SemanticRole.Button).AccessibleName(L("project_icon.default")).Focusable()
                            .Clickable(() => _ = Save(null)).Enabled(() => !saving.Value),
                        Spacer().Grow(), AlertButton(L("sidebar.cancel"), () => close(false)).Enabled(() => !saving.Value),
                        Dynamic(() => AlertButton(L(saving.Value ? "project_icon.saving" : "project_icon.choose"),
                            () => { if ((string?)selected.Value?["path"] is { } file) _ = Save(file); }, primary: true)
                            .Enabled(() => !saving.Value && selected.Value != null)
                            .Opacity(() => !saving.Value && selected.Value != null ? 1 : .5f))).Gap(8).AlignItems(Align.Center)
                ).Gap(12).AlignItems(Align.Stretch);
        }, wide: true, locked: () => saving.Value);
    }
}

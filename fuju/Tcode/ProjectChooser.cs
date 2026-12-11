using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed partial class ProjectChooser(Workspace owner)
    {
        private sealed record Choice(string Kind, string Label, string Path, bool Existing = false, JsonNode? Recent = null);
        private readonly Signal<string> typed = new(""), selected = new(""), failure = new("");
        private readonly Signal<JsonNode?> listing = new(null), recents = new(null);
        private readonly Signal<string> listingError = new(""), recentError = new("");
        private readonly Signal<bool> loading = new(true), scanning = new(true), busy = new(false);
        private readonly Signal<string?> created = new(null);
        private string requestedDirectory = "";
        private int generation;
        private bool open;
        private TextEditorNode? editor;
        private Action<bool>? close;

        private string L(string key) => owner.L("sidebar." + key);
        private string NewDirectory => owner.ReadSetting("new_project_dir")?.ToString() ?? "~/TcodeProjects";
        private string Start => owner.ReadSetting("project_start")?.ToString() switch
        {
            "custom" => owner.ReadSetting("project_start_custom")?.ToString() ?? "~",
            "new_project_dir" => NewDirectory,
            _ => "~"
        };
        private static bool IsAbsolute(string path) => path.StartsWith('/') || path.StartsWith('\\') || path.StartsWith('~')
            || path.Length > 2 && char.IsAsciiLetter(path[0]) && path[1] == ':' && path[2] is '/' or '\\';
        private static char Separator(string path) => path.Contains('\\') && !path.Contains('/') ? '\\' : '/';
        private static string Trailing(string path) => path.EndsWith(Separator(path)) ? path : path + Separator(path);
        private static string Clean(string path)
        {
            string text = path.TrimEnd('/', '\\');
            return text.Length == 0 || text.EndsWith(':') ? path : text;
        }
        private string PathValue => typed.Value.TrimStart() is { Length: > 0 } value && !IsAbsolute(value) ? Trailing(NewDirectory) + value : typed.Value;
        private (string Directory, string Filter) Target()
        {
            string path = PathValue.TrimStart();
            if (path.Length == 0 || path == "~") return (path.Length == 0 ? Start : path, "");
            int last = path.LastIndexOfAny(['/', '\\']);
            return last < 0 ? (Start, path) : (path[..(last + 1)], path[(last + 1)..]);
        }

        internal async Task Open()
        {
            open = true;
            try
            {
                await owner.SettingsDialog(L("add_project"), done =>
                {
                    close = done;
                    Effect.Start(() =>
                    {
                        _ = owner.IndexRevision;
                        if (created.Value is not string id || !owner.Common.Projects.TryGetValue(id, out var project)) return;
                        created.Value = null;
                        string root = Field(project, "root");
                        owner.window.Post(() =>
                        {
                            if (!open) return;
                            done(true);
                            _ = owner.SelectResult(owner.SendCommand("start_draft", new() { ["project_id"] = id, ["cwd"] = root }));
                        });
                    });
                    var body = Body();
                    RefreshDirectory();
                    _ = Scan();
                    return body;
                }, wide: true);
            }
            finally { open = false; generation++; }
        }

        private void Type(string value)
        {
            typed.Value = value;
            selected.Value = "";
            failure.Value = "";
            RefreshDirectory();
        }

        private void RefreshDirectory()
        {
            var (directory, _) = Target();
            if (directory == requestedDirectory) return;
            requestedDirectory = directory;
            listing.Value = null;
            listingError.Value = "";
            loading.Value = true;
            bool fallback = typed.Value.Trim().Length == 0 && owner.ReadSetting("project_start")?.ToString() == "new_project_dir";
            _ = ReadDirectory(++generation, directory, fallback);
        }

        private async Task ReadDirectory(int request, string directory, bool fallback)
        {
            var result = await owner.Query("browse_directories", new() { ["path"] = directory }).ConfigureAwait(false);
            if (result == null && fallback) result = await owner.Query("browse_directories", new() { ["path"] = "~" }).ConfigureAwait(false);
            owner.window.Post(() =>
            {
                if (!open || request != generation) return;
                listing.Value = result?["content"];
                listingError.Value = result == null ? owner.Error : "";
                loading.Value = false;
            });
        }

        private async Task Scan()
        {
            var result = await owner.Query("scan_external_history").ConfigureAwait(false);
            owner.window.Post(() =>
            {
                if (!open) return;
                recents.Value = result?["content"];
                recentError.Value = result == null ? owner.Error : "";
                scanning.Value = false;
            });
        }

        private List<Choice> Choices()
        {
            var (directory, filter) = Target();
            string actual = Field(listing.Value, "directory");
            var choices = new List<Choice>();
            if (typed.Value.Trim().Length == 0)
                foreach (var recent in Elements(recents.Value?["dirs"]))
                {
                    string path = Field(recent, "path");
                    choices.Add(new("recent", path.TrimEnd('/', '\\').Split('/', '\\').LastOrDefault() ?? path, path, Recent: recent));
                }
            if (Field(listing.Value, "parent") is { Length: > 0 } parent)
                choices.Add(new("up", "..", Trailing(parent)));
            string[] all = Elements(listing.Value?["entries"]).Select(entry => entry.ToString()).ToArray();
            foreach (string name in all.Where(name => (filter.StartsWith('.') || !name.StartsWith('.')) && name.StartsWith(filter, StringComparison.OrdinalIgnoreCase)))
            {
                string path = Trailing(actual) + name;
                choices.Add(new("folder", name, Trailing(path), owner.Projects.Any(project => Field(project, "root") == path)));
            }
            string leaf = filter.Trim();
            bool inNew = Clean(directory) == Clean(NewDirectory);
            if (leaf is not ("" or "." or "..") && (listing.Value != null || inNew && listingError.Value.Length != 0)
                && !all.Contains(leaf, StringComparer.OrdinalIgnoreCase))
                choices.Add(new("create", leaf, Trailing(actual.Length != 0 ? actual : directory) + leaf));
            return choices;
        }

        private Choice? Highlighted(List<Choice> choices) => choices.FirstOrDefault(row => row.Kind + row.Path == selected.Value)
            ?? (Target().Filter.Trim().Length == 0 ? null : choices.FirstOrDefault(row => row.Kind == "folder") ?? choices.FirstOrDefault(row => row.Kind == "create"));

        private Choice? Primary()
        {
            var row = Highlighted(Choices());
            if (row != null && row.Kind != "up") return row;
            string path = PathValue.Trim();
            if (path.Length == 0) return null;
            string actual = Field(listing.Value, "directory");
            return new Choice("typed", "", Clean(path), Target().Filter.Length == 0 && owner.Projects.Any(p => Field(p, "root") == actual));
        }

        private void Enter(Choice row)
        {
            Type(row.Path);
            editor?.Focus();
        }

        private async Task Submit(Choice? choice)
        {
            if (choice == null || busy.Value || !open || owner.ViewOnly) return;
            busy.Value = true;
            failure.Value = "";
            var (directory, _) = Target();
            // Host updates can rebuild the row that submitted this request before it replies.
            var response = await (choice.Kind == "create"
                ? owner.SendCommand("create_new_project", new() { ["name"] = choice.Label,
                    ["parent"] = Clean(directory) == Clean(NewDirectory) ? null : Field(listing.Value, "directory") })
                : owner.SendCommand("create_project", new() { ["root"] = Clean(choice.Path) })).ConfigureAwait(false);
            string id = response?["content"]?.ToString() ?? "";
            owner.window.Post(() =>
            {
                if (!open) return;
                if (id.Length == 0)
                {
                    failure.Value = L("path_rejected").Replace("%{reason}", response == null ? owner.Error : L("create_project_no_response"));
                    busy.Value = false;
                }
                else if (choice.Recent?["threads"] is JsonArray threads) _ = Import(id, threads);
                else created.Value = id;
            });
        }
    }
}

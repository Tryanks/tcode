using System.Text.Json.Nodes;

namespace Tcode.Host;

internal sealed class WorkspaceListing
{
    private const int Limit = 8000;
    private readonly JsonArray entries = [];
    private readonly JsonArray unreadable = [];
    private bool truncated;
    private static readonly HashSet<string> Skipped = [".git", "node_modules", "target", "dist", "build", ".next",
        ".venv", "venv", "__pycache__", ".idea", ".cache"];

    internal static async Task<JsonObject> ReadAsync(string directory, CancellationToken cancel)
    {
        var git = new GitProcess(directory, cancel);
        var listing = new WorkspaceListing();
        if (await git.RootAsync() != null)
        {
            var output = (await git.TryAsync("ls-files", "-z", "--cached", "--others", "--exclude-standard"))
                .RequireSuccess("git ls-files");
            listing.FromGit(output);
        }
        else listing.Walk(directory, cancel);
        return Wire.Tag("active_workspace", new JsonObject
        {
            ["entries"] = listing.entries, ["unreadable"] = listing.unreadable, ["truncated"] = listing.truncated
        });
    }

    private void Add(string path, bool isDirectory)
    {
        if (entries.Count == Limit)
        {
            truncated = true;
            return;
        }
        var slash = path.LastIndexOf('/');
        entries.Add(new JsonObject
        {
            ["rel_path"] = path, ["basename"] = path[(slash + 1)..], ["parent"] = slash < 0 ? "" : path[..slash], ["is_dir"] = isDirectory
        });
    }

    private void FromGit(CommandOutput result)
    {
        var folders = new SortedSet<string>(StringComparer.Ordinal);
        var files = new List<string>();
        var paths = result.Text;
        if (result.Truncated)
        {
            truncated = true;
            paths = paths[..(paths.LastIndexOf('\0') + 1)];
        }
        foreach (var path in paths.Split('\0', StringSplitOptions.RemoveEmptyEntries))
        {
            if (folders.Count + files.Count >= Limit) { truncated = true; break; }
            for (var slash = path.IndexOf('/'); slash >= 0; slash = path.IndexOf('/', slash + 1))
                folders.Add(path[..slash]);
            files.Add(path);
        }
        foreach (var path in folders) Add(path, true);
        foreach (var path in files) Add(path, false);
    }

    private void Walk(string directory, CancellationToken cancel)
    {
        var pending = new Queue<DirectoryInfo>();
        pending.Enqueue(new DirectoryInfo(directory));
        while (pending.TryDequeue(out var next))
        {
            try
            {
                foreach (var item in next.EnumerateFileSystemInfos())
                {
                    cancel.ThrowIfCancellationRequested();
                    if (Skipped.Contains(item.Name)) continue;
                    var descend = item is DirectoryInfo && (item.Attributes & FileAttributes.ReparsePoint) == 0;
                    var relative = Path.GetRelativePath(directory, item.FullName).Replace(Path.DirectorySeparatorChar, '/');
                    Add(relative, descend);
                    if (truncated) return;
                    if (descend) pending.Enqueue((DirectoryInfo)item);
                }
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                if (WorkspaceAccess.PathComparer.Equals(next.FullName, directory)) throw new ProtocolException("io_error", ex.Message);
                unreadable.Add($"{next.FullName}: {ex.Message}");
            }
        }
    }
}

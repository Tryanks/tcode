using System.Text.Json.Nodes;

namespace Tcode.Host;

internal sealed record UsageDirectory(string Provider, string Id, string Directory)
{
    internal static JsonObject Measure(string root, IReadOnlyList<UsageDirectory> accounts, CancellationToken cancel)
    {
        var results = new JsonArray();
        var used = new HashSet<string>(WorkspaceAccess.PathComparer);
        foreach (var group in accounts.GroupBy(a => a.Provider))
        {
            var profiles = new JsonArray();
            long groupSize = 0;
            foreach (var entry in group)
            {
                var folder = Path.GetFullPath(entry.Directory);
                if (!used.Add(folder) || !System.IO.Directory.Exists(folder)) continue;
                long size = 0;
                var parts = new JsonArray();
                foreach (var (name, value) in Parts(folder, cancel))
                {
                    parts.Add(new JsonObject { ["name"] = name, ["bytes"] = value });
                    size += value;
                }
                groupSize += size;
                profiles.Add(new JsonObject
                {
                    ["profile_id"] = entry.Id, ["dirs"] = new JsonArray(folder), ["bytes"] = size,
                    ["parts"] = new JsonArray(parts.OrderByDescending(p => (long?)p!["bytes"])
                        .Select(p => p!.DeepClone()).ToArray())
                });
            }
            if (profiles.Count != 0)
                results.Add(new JsonObject { ["provider"] = group.Key, ["bytes"] = groupSize, ["accounts"] = profiles });
        }
        long history = 0, images = 0, trees = 0, other = 0;
        foreach (var (name, bytes) in Parts(root, cancel, used))
        {
            if (name.StartsWith("tcode.db", StringComparison.Ordinal) || name is "blobs" or "managed") history += bytes;
            else if (name is "attachments" or "image-previews" or "previews") images += bytes;
            else if (name == "worktrees") trees += bytes;
            else other += bytes;
        }
        return new()
        {
            ["measured_at"] = Wire.Now / 1000, ["providers"] = results,
            ["tcode"] = new JsonObject
            {
                ["dir"] = root, ["conversations"] = history, ["images"] = images,
                ["worktrees"] = trees, ["other"] = other
            }
        };
    }

    private static IEnumerable<(string Name, long Bytes)> Parts(string folder, CancellationToken cancel,
        HashSet<string>? excluded = null)
    {
        var pending = new Stack<FileSystemInfo>();
        var options = new EnumerationOptions
        {
            RecurseSubdirectories = false, IgnoreInaccessible = false, AttributesToSkip = FileAttributes.ReparsePoint
        };
        foreach (var top in new DirectoryInfo(folder).EnumerateFileSystemInfos("*", options))
        {
            long size = 0;
            pending.Push(top);
            while (pending.TryPop(out var next))
            {
                cancel.ThrowIfCancellationRequested();
                if (excluded?.Contains(next.FullName) == true) continue;
                if (next is FileInfo file) size += file.Length;
                else if (next is DirectoryInfo directory)
                    foreach (var child in directory.EnumerateFileSystemInfos("*", options)) pending.Push(child);
            }
            yield return (top.Name, size);
        }
    }
}

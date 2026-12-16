using System.Runtime.InteropServices;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal sealed record UsageDirectory(string Provider, string Id, string[] Directories)
{
    internal static JsonObject Measure(string root, IReadOnlyList<UsageDirectory> accounts, CancellationToken cancel)
    {
        var walk = new Walk(cancel);
        string data = walk.Add(root) ?? throw new DirectoryNotFoundException(root);
        var owners = accounts.Select(a => a with
        {
            Directories = a.Directories.Select(walk.Add).OfType<string>().ToArray()
        }).ToArray();

        long history = 0, images = 0, trees = 0, other = walk.Allocated(new DirectoryInfo(data));
        foreach (var (name, bytes) in walk.Parts(data))
        {
            if (name.StartsWith("tcode.db", StringComparison.Ordinal) || name is "blobs" or "managed") history += bytes;
            else if (name is "attachments" or "image-previews-v1" or "image-previews" or "previews") images += bytes;
            else if (name == "worktrees") trees += bytes;
            else other += bytes;
        }

        var results = new List<JsonObject>();
        foreach (var group in owners.GroupBy(a => a.Provider))
        {
            var profiles = new List<JsonObject>();
            long groupSize = 0;
            foreach (var entry in group)
            {
                var parts = entry.Directories.SelectMany(walk.Parts).Where(p => p.Bytes != 0).ToList();
                if (parts.Count == 0) continue;
                long size = parts.Sum(p => p.Bytes) + entry.Directories.Sum(path => walk.Allocated(new DirectoryInfo(path)));
                groupSize += size;
                profiles.Add(new()
                {
                    ["profile_id"] = entry.Id, ["bytes"] = size,
                    ["dirs"] = new JsonArray([.. entry.Directories.Select(d => (JsonNode)Shown(d))]),
                    ["parts"] = new JsonArray([.. parts.OrderByDescending(p => p.Bytes).Take(5)
                        .Select(p => new JsonObject { ["name"] = p.Name, ["bytes"] = p.Bytes })])
                });
            }
            if (profiles.Count != 0)
                results.Add(new() { ["provider"] = group.Key, ["bytes"] = groupSize, ["accounts"] = Largest(profiles) });
        }
        return new()
        {
            ["measured_at"] = Wire.Now / 1000, ["providers"] = Largest(results),
            ["tcode"] = new JsonObject
            {
                ["dir"] = Shown(root), ["conversations"] = history, ["images"] = images,
                ["worktrees"] = trees, ["other"] = other
            }
        };
    }

    private static JsonArray Largest(List<JsonObject> rows) => new([.. rows.OrderByDescending(p => (long?)p["bytes"])]);

    private static string Shown(string path)
    {
        string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        if (home.Length == 0) return path;
        if (WorkspaceAccess.PathComparer.Equals(home, path)) return "~";
        return path.StartsWith(home + Path.DirectorySeparatorChar, OperatingSystem.IsWindows()
            ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal) ? "~" + path[home.Length..] : path;
    }

    private sealed class Walk(CancellationToken cancel)
    {
        private readonly HashSet<string> roots = new(WorkspaceAccess.PathComparer);
        private readonly HashSet<(ulong Device, ulong Inode)> linked = [];
        private bool native = OperatingSystem.IsLinux() || OperatingSystem.IsMacOS();
        private static readonly EnumerationOptions Options = new() { IgnoreInaccessible = true, AttributesToSkip = 0 };

        internal string? Add(string path)
        {
            try
            {
                if (!Directory.Exists(path)) return null;
                string real = WorkspaceAccess.RealPath(Path.GetFullPath(path));
                return roots.Add(real) ? real : null;
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException or ProtocolException)
            {
                return null;
            }
        }

        internal IEnumerable<(string Name, long Bytes)> Parts(string folder)
        {
            var pending = new Stack<FileSystemInfo>();
            foreach (var top in new DirectoryInfo(folder).EnumerateFileSystemInfos("*", Options))
            {
                long size = 0;
                pending.Push(top);
                while (pending.TryPop(out var next))
                {
                    cancel.ThrowIfCancellationRequested();
                    if (roots.Contains(next.FullName)) continue;
                    try
                    {
                        size += Allocated(next);
                        if (next is DirectoryInfo dir && !dir.Attributes.HasFlag(FileAttributes.ReparsePoint))
                            foreach (var child in dir.EnumerateFileSystemInfos("*", Options)) pending.Push(child);
                    }
                    catch (Exception error) when (error is IOException or UnauthorizedAccessException) { }
                }
                yield return (top.Name, size);
            }
        }

        internal long Allocated(FileSystemInfo entry)
        {
            if (native)
            {
                try
                {
                    if (OperatingSystem.IsLinux() && statx(-100, entry.FullName, 0x100, 0x504, out var stat) == 0 &&
                        (stat.Mask & 0x504) == 0x504)
                        return Bytes(stat.Device, stat.Inode, stat.Links, stat.Blocks);
                    if (OperatingSystem.IsMacOS())
                    {
                        int status = RuntimeInformation.ProcessArchitecture == Architecture.X64
                            ? IntelStat(entry.FullName, out var mac) : ArmStat(entry.FullName, out mac);
                        if (status == 0) return Bytes(mac.Device, mac.Inode, mac.Links, mac.Blocks);
                    }
                }
                catch (EntryPointNotFoundException) { native = false; }
            }
            return entry is FileInfo file ? file.Length : 0;
        }

        private long Bytes(ulong device, ulong inode, uint links, long blocks)
            => links > 1 && !linked.Add((device, inode)) ? 0 : blocks * 512;
    }

    [StructLayout(LayoutKind.Explicit, Size = 256)]
    private struct LinuxStatus
    {
        [FieldOffset(0)] internal uint Mask;
        [FieldOffset(16)] internal uint Links;
        [FieldOffset(32)] internal ulong Inode;
        [FieldOffset(48)] internal long Blocks;
        [FieldOffset(136)] internal ulong Device;
    }

    [StructLayout(LayoutKind.Explicit, Size = 144)]
    private struct MacStatus
    {
        [FieldOffset(0)] internal uint Device;
        [FieldOffset(6)] internal ushort Links;
        [FieldOffset(8)] internal ulong Inode;
        [FieldOffset(104)] internal long Blocks;
    }

    [DllImport("libc")]
    private static extern int statx(int fd, [MarshalAs(UnmanagedType.LPUTF8Str)] string path, int flags, uint mask, out LinuxStatus status);
    [DllImport("libc", EntryPoint = "lstat$INODE64")]
    private static extern int IntelStat([MarshalAs(UnmanagedType.LPUTF8Str)] string path, out MacStatus status);
    [DllImport("libc", EntryPoint = "lstat")]
    private static extern int ArmStat([MarshalAs(UnmanagedType.LPUTF8Str)] string path, out MacStatus status);
}

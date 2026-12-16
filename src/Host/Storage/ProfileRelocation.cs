namespace Tcode.Host;

internal sealed class ProfileRelocation(string root, string? previous)
{
    private static readonly string[] ProfileFiles = ["tcode.db", "tcode.db.migrating", "sessions.json", "settings.json",
        "secrets.json", "traverse.json", "device.json", "remote.json", "hosts.json", "control_activity.json"];
    private static readonly HashSet<string> Local = new(WorkspaceAccess.PathComparer)
    {
        "managed", "tcode.lock", "tcode.starting", "device.lock", "hosts.lock", ".DS_Store",
        ".relocating", "tcode.relocating", "tcode.relocated"
    };

    private readonly string staging = Path.Combine(root, ".relocating");
    private readonly string legacyStaging = Path.Combine(root, "tcode.relocating");

    internal static bool HasData(string path)
    {
        try
        {
            return Directory.EnumerateFiles(path).Any(file => ProfileFiles.Contains(Path.GetFileName(file), WorkspaceAccess.PathComparer)
                || file.EndsWith(".jsonl", StringComparison.Ordinal));
        }
        catch (DirectoryNotFoundException) { return false; }
    }

    internal bool Pending => Directory.Exists(staging) || Directory.Exists(legacyStaging)
        || previous != null && !HasData(root) && HasData(previous);

    internal void Run(Action<long, long> progress, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        CheckDirectory(staging);
        CheckDirectory(legacyStaging);
        bool interrupted = Directory.Exists(staging) || Directory.Exists(legacyStaging);
        if (previous == null || !Directory.Exists(previous))
        {
            if (!Directory.Exists(staging) && Directory.Exists(legacyStaging) &&
                !Directory.EnumerateFileSystemEntries(legacyStaging).Any() && HasData(root))
            {
                Directory.Delete(legacyStaging);
                return;
            }
            throw new IOException($"The previous Tcode directory is missing. Restore it before finishing the move to {root}.");
        }
        var from = WorkspaceAccess.RealPath(Path.GetFullPath(previous));
        var to = WorkspaceAccess.RealPath(Path.GetFullPath(root));
        if (WorkspaceAccess.Within(from, to) || WorkspaceAccess.Within(to, from))
            throw new IOException($"Cannot relocate {previous} to {root}. The directories overlap.");
        using var ownership = ProfilePaths.Own(from);
        var retired = Path.Combine(from, "tcode.relocated");
        CheckDirectory(retired);
        if (ProfileStore.Initialized(from))
            throw new IOException($"A managed Tcode profile is already in {from}. Set TCODE_DATA_DIR to that directory to open it.");

        var entries = new DirectoryInfo(from).GetFileSystemInfos().Where(e => !Local.Contains(e.Name)).ToList();
        if (Directory.Exists(legacyStaging) && Directory.Exists(retired))
            entries.AddRange(new DirectoryInfo(retired).GetFileSystemInfos().Where(e => !Local.Contains(e.Name)));
        if (!HasData(from) && !HasData(retired) && !(Directory.Exists(legacyStaging) && HasData(root)))
            throw new IOException($"Cannot resume relocation. No original profile was found in {from}.");
        var pending = new List<FileSystemInfo>();
        var seen = new HashSet<string>(WorkspaceAccess.PathComparer);
        long total = 0;
        foreach (var entry in entries)
        {
            var target = Path.Combine(root, entry.Name);
            if (!seen.Add(entry.Name)) throw Conflict(target);
            if (Path.Exists(target) || new FileInfo(target).LinkTarget != null)
            {
                if (!interrupted || !Same(entry, target, cancel)) throw Conflict(target);
                continue;
            }
            total = checked(total + Size(entry, cancel));
            pending.Add(entry);
        }
        Publish(pending, total, progress, cancel);
        Finish(legacyStaging);
        Finish(staging);
    }

    private static void CheckDirectory(string path)
    {
        if (new DirectoryInfo(path).LinkTarget != null || File.Exists(path))
            throw new IOException($"Expected a private directory for relocation at {path}.");
    }

    private void Publish(List<FileSystemInfo> pending, long total, Action<long, long> progress, CancellationToken cancel)
    {
        ProfilePaths.CreatePrivateDirectory(staging);
        var attempt = Path.Combine(staging, Guid.NewGuid().ToString("N"));
        ProfilePaths.CreatePrivateDirectory(attempt);
        try
        {
            long copied = 0;
            var buffer = new byte[131072];
            foreach (var entry in pending)
                Copy(entry, Path.Combine(attempt, entry.Name), buffer, count => progress(copied += count, total), cancel);
            cancel.ThrowIfCancellationRequested();
            foreach (var entry in pending.OrderBy(e => e.Name == "tcode.db"))
            {
                var source = Path.Combine(attempt, entry.Name);
                var target = Path.Combine(root, entry.Name);
                if (entry is DirectoryInfo) Directory.Move(source, target);
                else File.Move(source, target);
            }
        }
        finally { Directory.Delete(attempt, true); }
    }

    private static void Copy(FileSystemInfo entry, string path, byte[] buffer, Action<int> progress, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        if (entry.LinkTarget is { } link)
        {
            if (entry is DirectoryInfo) Directory.CreateSymbolicLink(path, link);
            else File.CreateSymbolicLink(path, link);
        }
        else if (entry is DirectoryInfo folder)
        {
            ProfilePaths.CreatePrivateDirectory(path);
            foreach (var item in folder.EnumerateFileSystemInfos()) Copy(item, Path.Combine(path, item.Name), buffer, progress, cancel);
        }
        else
        {
            using var input = File.OpenRead(entry.FullName);
            using var output = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None);
            while (input.Read(buffer) is int n && n > 0)
            {
                cancel.ThrowIfCancellationRequested();
                output.Write(buffer, 0, n);
                progress(n);
            }
            output.Flush(true);
            if (!OperatingSystem.IsWindows()) File.SetUnixFileMode(path, File.GetUnixFileMode(entry.FullName));
        }
    }

    private void Finish(string path)
    {
        if (!Directory.Exists(path)) return;
        if (!Directory.EnumerateFileSystemEntries(path).Any()) Directory.Delete(path);
        else
        {
            var backup = Path.Combine(root, "managed", "interrupted-" + Guid.NewGuid().ToString("N"));
            ProfilePaths.CreatePrivateDirectory(Path.GetDirectoryName(backup)!);
            Directory.Move(path, backup);
        }
    }

    private static IOException Conflict(string target)
        => new($"Both Tcode profiles contain {target}. Resolve the conflict before starting Tcode again.");

    private static long Size(FileSystemInfo entry, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        if (entry.LinkTarget != null) return 0;
        return entry is FileInfo file ? file.Length :
            ((DirectoryInfo)entry).EnumerateFileSystemInfos().Sum(item => Size(item, cancel));
    }

    private static bool Same(FileSystemInfo entry, string path, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        if (entry.LinkTarget != new FileInfo(path).LinkTarget) return false;
        if (entry.LinkTarget != null) return true;
        if (entry is DirectoryInfo folder)
        {
            if (!Directory.Exists(path)) return false;
            var children = folder.GetFileSystemInfos();
            return children.Length == Directory.EnumerateFileSystemEntries(path).Count()
                && children.All(item => Same(item, Path.Combine(path, item.Name), cancel));
        }
        if (!File.Exists(path)) return false;
        using var original = File.OpenRead(entry.FullName);
        using var copy = File.OpenRead(path);
        if (original.Length != copy.Length) return false;
        Span<byte> a = stackalloc byte[8192], b = stackalloc byte[8192];
        while (original.Read(a) is int n && n > 0)
        {
            cancel.ThrowIfCancellationRequested();
            if (copy.ReadAtLeast(b[..n], n, throwOnEndOfStream: false) != n || !a[..n].SequenceEqual(b[..n])) return false;
        }
        return true;
    }
}

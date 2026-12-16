namespace Tcode.Host;

internal sealed class ProjectCopy(string source, string destination)
{
    private readonly List<Original> originals = [];

    private sealed record Original(FileSystemInfo Entry, string? Link, DateTime Modified, long? Bytes, string[]? Children)
    {
        internal void Check(bool deleting)
        {
            Entry.Refresh();
            if (Entry.LinkTarget == Link && (Link != null || Entry.Exists && Unchanged(deleting))) return;
            throw new IOException($"The project changed while copying {Entry.FullName}. The original was left in place.");
        }

        private bool Unchanged(bool deleting)
        {
            if (Entry is FileInfo file) return file.LastWriteTimeUtc == Modified && file.Length == Bytes;
            var directory = (DirectoryInfo)Entry;
            // On NTFS a parent enumeration can carry a stale directory timestamp.
            // Compare the actual membership instead. During bottom-up removal all
            // previously checked children should already have been removed.
            var current = directory.EnumerateFileSystemInfos();
            return deleting ? !current.Any()
                : current.Select(e => e.Name).Order(StringComparer.Ordinal).SequenceEqual(Children!);
        }
    }

    internal static ProjectCopy Publish(string from, string to, CancellationToken cancel)
    {
        string stage = to + ".tcode-" + Guid.NewGuid().ToString("N");
        var copy = new ProjectCopy(from, to);
        try
        {
            copy.Save(new DirectoryInfo(from), stage, cancel);
            foreach (var original in copy.originals)
            {
                cancel.ThrowIfCancellationRequested();
                original.Check(false);
            }
            Directory.Move(stage, to);
            return copy;
        }
        catch
        {
            if (Directory.Exists(stage)) Directory.Delete(stage, true);
            throw;
        }
    }

    private void Save(FileSystemInfo entry, string path, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        entry.Refresh();
        string? link = entry.LinkTarget;
        var children = link == null && entry is DirectoryInfo folder ? folder.GetFileSystemInfos() : null;
        originals.Add(new(entry, link, entry.LastWriteTimeUtc, link == null && entry is FileInfo file ? file.Length : null,
            children?.Select(child => child.Name).Order(StringComparer.Ordinal).ToArray()));
        if (link != null)
        {
            if (entry is DirectoryInfo) Directory.CreateSymbolicLink(path, link);
            else File.CreateSymbolicLink(path, link);
        }
        else if (children != null)
        {
            Directory.CreateDirectory(path);
            foreach (var child in children)
                Save(child, Path.Combine(path, child.Name), cancel);
            if (!OperatingSystem.IsWindows()) File.SetUnixFileMode(path, File.GetUnixFileMode(entry.FullName));
            Directory.SetLastWriteTimeUtc(path, entry.LastWriteTimeUtc);
        }
        else File.Copy(entry.FullName, path);
    }

    internal void RemoveOriginals()
    {
        foreach (var original in originals)
        {
            original.Check(false);
            string path = Path.Combine(destination, Path.GetRelativePath(source, original.Entry.FullName));
            FileSystemInfo copy = original.Entry is DirectoryInfo ? new DirectoryInfo(path) : new FileInfo(path);
            if (copy.LinkTarget != original.Link || original.Link == null && (!copy.Exists ||
                copy is FileInfo && !Matches(original.Entry.FullName, path)))
                throw new IOException($"The copy changed at {path}. The original was left in place.");
        }
        for (int i = originals.Count - 1; i >= 0; --i)
        {
            var original = originals[i];
            original.Check(true);
            original.Entry.Delete();
        }
    }

    private static bool Matches(string original, string published)
    {
        using var left = File.OpenRead(original);
        using var right = File.OpenRead(published);
        if (left.Length != right.Length) return false;
        Span<byte> a = stackalloc byte[8192];
        Span<byte> b = stackalloc byte[8192];
        int count;
        while ((count = left.Read(a)) > 0)
        {
            right.ReadExactly(b[..count]);
            if (!a[..count].SequenceEqual(b[..count])) return false;
        }
        return right.Position == right.Length;
    }
}

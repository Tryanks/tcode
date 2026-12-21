using System.Formats.Tar;
using System.Text.Json.Nodes;
using static Tcode.Host.WorkspaceAccess;

namespace Tcode.Host;

internal static class MoveTar
{
    private static string Clean(string name)
    {
        if (name.StartsWith("./", StringComparison.Ordinal)) name = name[2..];
        name = name.TrimEnd('/');
        if (name == ".") return string.Empty;
        if (name.Length == 0 || name.Contains('\\') || name.Contains('\0') || name.StartsWith('/') ||
            name.Split('/').Any(part => part is "" or "." or ".." || part.Equals(".git", StringComparison.OrdinalIgnoreCase)
                || OperatingSystem.IsWindows() && (part.Contains(':') || part.EndsWith(' ') || part.EndsWith('.'))))
            throw new InvalidDataException("Invalid archive path.");
        return name;
    }

    private static IEnumerable<FileSystemInfo> Walk(string root, CancellationToken cancel)
    {
        var work = new Stack<DirectoryInfo>();
        work.Push(new DirectoryInfo(root));
        while (work.TryPop(out var folder))
        {
            cancel.ThrowIfCancellationRequested();
            foreach (var item in folder.EnumerateFileSystemInfos())
            {
                cancel.ThrowIfCancellationRequested();
                yield return item;
                if (item is DirectoryInfo dir && item.LinkTarget == null && !item.Attributes.HasFlag(FileAttributes.ReparsePoint))
                    work.Push(dir);
            }
        }
    }

    internal static long Size(string root, CancellationToken cancel)
        => Walk(root, cancel).OfType<FileInfo>().Where(file => file.LinkTarget == null).Sum(file => file.Length);

    private static void CheckLink(string root, string path, string target)
    {
        if (target.Length == 0 || target.Contains('\\') || target.Contains('\0') || Path.IsPathRooted(target)
            || !Within(root, Path.GetFullPath(target, Path.GetDirectoryName(path)!)))
            throw new InvalidDataException($"The symbolic link {Path.GetFileName(path)} points outside this checkout.");
    }

    internal static async Task TreeAsync(TarWriter writer, string source, string prefix, bool links, CancellationToken cancel)
    {
        if (new DirectoryInfo(source).LinkTarget != null) throw new InvalidDataException("A source directory is a symbolic link.");
        foreach (var item in Walk(source, cancel))
        {
            var relative = Path.GetRelativePath(source, item.FullName).Replace(Path.DirectorySeparatorChar, '/');
            var name = Clean(prefix + relative);
            if (item.LinkTarget is string target)
            {
                if (!links) throw new InvalidDataException("Attached files cannot be symbolic links.");
                target = target.Replace(Path.DirectorySeparatorChar, '/');
                CheckLink(source, item.FullName, target);
                await writer.WriteEntryAsync(new PaxTarEntry(TarEntryType.SymbolicLink, name) { LinkName = target }, cancel);
            }
            else
            {
                if (item.Attributes.HasFlag(FileAttributes.ReparsePoint)) throw new InvalidDataException("Unsupported filesystem alias.");
                await writer.WriteEntryAsync(item.FullName, name, cancel);
            }
        }
    }

    internal static async Task IgnoredAsync(TarWriter writer, IEnumerable<MoveCheckout> checkouts, CancellationToken cancel)
    {
        foreach (var checkout in checkouts)
            foreach (var path in checkout.Ignored)
            {
                var name = Clean(path);
                var file = Path.Combine(checkout.Path, name);
                RequireUnder(checkout.Path, file);
                if (!File.Exists(file)) throw new IOException("An included ignored file disappeared during the move.");
                await writer.WriteEntryAsync(file, checkout.Label + "/" + name, cancel);
            }
    }

    internal static async Task WriteAsync(string path, Func<TarWriter, Task> append)
    {
        await using var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None, 131072, true);
        await using var archive = new TarWriter(stream, TarEntryFormat.Pax, leaveOpen: true);
        await append(archive);
    }

    internal static async Task ExtractAsync(string archive, string root, CancellationToken cancel,
        bool links = false, IReadOnlyDictionary<string, string>? checkouts = null)
    {
        var symlinks = new List<(string Path, string Target)>();
        await using var stream = new FileStream(archive, FileMode.Open, FileAccess.Read, FileShare.Read, 131072, true);
        await using var reader = new TarReader(stream, leaveOpen: true);
        while (await reader.GetNextEntryAsync(cancellationToken: cancel) is { } entry)
        {
            var name = Clean(entry.Name);
            if (name.Length == 0 && entry.EntryType == TarEntryType.Directory) continue;
            var folder = root;
            if (checkouts != null)
            {
                var pieces = name.Split('/', 2);
                if (pieces.Length != 2 || !checkouts.TryGetValue(pieces[0], out folder) ||
                    entry.EntryType is not (TarEntryType.RegularFile or TarEntryType.V7RegularFile))
                    throw new InvalidDataException("Unexpected ignored file.");
                name = pieces[1];
            }
            var path = Path.GetFullPath(name, folder);
            RequireUnder(folder, path);
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            switch (entry.EntryType)
            {
                case TarEntryType.Directory:
                    Directory.CreateDirectory(path);
                    break;
                case TarEntryType.RegularFile or TarEntryType.V7RegularFile:
                    await using (var output = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None, 131072, true))
                        if (entry.DataStream != null) await entry.DataStream.CopyToAsync(output, cancel);
                    if (new FileInfo(path).Length != entry.Length) throw new InvalidDataException("Truncated transferred file.");
                    if (!OperatingSystem.IsWindows()) File.SetUnixFileMode(path, entry.Mode & (UnixFileMode)0x1ff);
                    File.SetLastWriteTimeUtc(path, entry.ModificationTime.UtcDateTime);
                    break;
                case TarEntryType.SymbolicLink when links:
                    CheckLink(folder, path, entry.LinkName);
                    symlinks.Add((path, entry.LinkName));
                    break;
                default: throw new InvalidDataException($"Unsupported archive entry {entry.EntryType}.");
            }
        }
        foreach (var (path, target) in symlinks)
        {
            RequireUnder(root, path);
            if (Directory.Exists(Path.GetFullPath(target, Path.GetDirectoryName(path)!)))
                Directory.CreateSymbolicLink(path, target);
            else File.CreateSymbolicLink(path, target);
        }
    }
}

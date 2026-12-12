using System.Text;

namespace Tcode;

internal sealed class WorkspaceFiles(string directory)
{
    internal sealed record Entry(string Path, string Name, bool Folder, long Size);
    internal sealed record Document(string Path, string Text, bool Bom, string Newline);
    private readonly string root = Path.GetFullPath(directory);
    private static readonly UTF8Encoding Utf8 = new(false, true);
    private const int Limit = 512 * 1024;
    private static readonly Lock SaveLock = new();

    private string Resolve(string relative)
    {
        if (relative.Length == 0) return root;
        if (Path.IsPathRooted(relative))
            throw new IOException("Choose a path within the project.");
        string path = root;
        foreach (string part in relative.Split(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar))
        {
            if (part is "" or "." or ".." || part.Equals(".git", StringComparison.OrdinalIgnoreCase))
                throw new IOException("Choose a path within the project.");
            path = Path.Combine(path, part);
            if (File.GetAttributes(path).HasFlag(FileAttributes.ReparsePoint))
                throw new IOException("Links cannot be opened in the project editor.");
        }
        return path;
    }

    public Task<Entry[]> List(string folder, CancellationToken token) => Task.Run(() =>
    {
        var entries = new List<Entry>();
        foreach (var item in new DirectoryInfo(Resolve(folder)).EnumerateFileSystemInfos())
        {
            token.ThrowIfCancellationRequested();
            if (item.Name.Equals(".git", StringComparison.OrdinalIgnoreCase) ||
                item.Attributes.HasFlag(FileAttributes.ReparsePoint)) continue;
            entries.Add(new(Path.Combine(folder, item.Name), item.Name, item is DirectoryInfo,
                item is FileInfo file ? file.Length : 0));
        }
        return entries.OrderByDescending(item => item.Folder)
            .ThenBy(item => item.Name, StringComparer.OrdinalIgnoreCase).ToArray();
    }, token);

    public Task<Document> Read(string relative, CancellationToken token) => Task.Run(() => ReadFile(relative), token);

    private Document ReadFile(string relative)
    {
        using var stream = new FileStream(Resolve(relative), FileMode.Open, FileAccess.Read,
            FileShare.Read | FileShare.Delete, 4096, FileOptions.SequentialScan);
        if (stream.Length > Limit)
            throw new IOException("The project editor opens files up to 512 KiB.");
        byte[] bytes = new byte[stream.Length];
        stream.ReadExactly(bytes);
        bool bom = bytes.AsSpan().StartsWith(Encoding.UTF8.Preamble);
        if (bytes.AsSpan().Contains((byte)0))
            throw new IOException("This file is not UTF-8 text.");
        string text = Utf8.GetString(bytes.AsSpan(bom ? 3 : 0));
        bool crlf = text.Contains("\r\n", StringComparison.Ordinal) &&
            !text.Replace("\r\n", "").Contains('\n');
        return new(relative, crlf ? text.Replace("\r\n", "\n") : text, bom, crlf ? "\r\n" : "\n");
    }

    public Task<Document> Save(Document original, string text, CancellationToken token) => Task.Run(() =>
    {
        var encoding = original.Bom ? new UTF8Encoding(true, true) : Utf8;
        if (original.Newline == "\r\n") text = text.Replace("\r\n", "\n");
        string toWrite = original.Newline == "\n" ? text : text.Replace("\n", original.Newline);
        if (encoding.GetByteCount(toWrite) + encoding.Preamble.Length > Limit)
            throw new IOException("This edit would exceed the editor’s 512 KiB limit.");
        var path = Resolve(original.Path);
        if (File.GetAttributes(path).HasFlag(FileAttributes.ReadOnly))
            throw new IOException("The file is read-only.");
        var temp = Path.Combine(Path.GetDirectoryName(path)!, Path.GetRandomFileName());
        var options = new FileStreamOptions { Mode = FileMode.CreateNew, Access = FileAccess.Write };
        if (!OperatingSystem.IsWindows()) options.UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite;
        var writer = new StreamWriter(temp, encoding, options);
        try
        {
            using (writer) writer.Write(toWrite);
            lock (SaveLock)
            {
                token.ThrowIfCancellationRequested();
                if (ReadFile(original.Path) != original)
                    throw new IOException("The file changed on disk. Copy your edits and reopen it before saving.");
                if (!OperatingSystem.IsWindows()) File.SetUnixFileMode(temp, File.GetUnixFileMode(path));
                File.Move(temp, path, true);
                return original with { Text = text };
            }
        }
        finally
        {
            File.Delete(temp);
        }
    }, token);

    public void Create(string folder, string name, bool directory)
    {
        if (string.IsNullOrWhiteSpace(name) || name is "." or ".." || name != Path.GetFileName(name) ||
            name.Equals(".git", StringComparison.OrdinalIgnoreCase) || name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0)
            throw new IOException("Enter one file or folder name.");
        var path = Path.Combine(Resolve(folder), name);
        if (directory)
        {
            if (Path.Exists(path)) throw new IOException("The name is already in use.");
            Directory.CreateDirectory(path);
        }
        else
        {
            using var file = new FileStream(path, FileMode.CreateNew, FileAccess.Write);
        }
    }
}

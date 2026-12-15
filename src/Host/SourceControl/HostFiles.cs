using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal sealed partial class HostFiles(string scratchRoot) : IHostModule
{
    internal static string ScratchRoot
    {
        get
        {
            var documents = Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments);
            if (string.IsNullOrWhiteSpace(documents))
                documents = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Documents");
            if (!Path.IsPathFullyQualified(documents))
                throw new ProtocolException("documents_unavailable", "Host documents directory is unavailable.");
            return Path.GetFullPath(Path.Combine(documents, "Tcode"));
        }
    }

    internal const int FilePreviewLimit = 512 * 1024;
    private const int AttachmentLimit = 10 * 1024 * 1024;
    private const int UploadLimit = 256 * 1024 * 1024;
    internal const int NetworkLimit = (16 * 1024 * 1024 - 128) / 4 * 3;

    public void Register(HostRuntime host)
    {
        foreach (var name in new[]
        {
            "browse_icon_images", "browse_directories", "read_icon_image", "read_image_preview", "read_project_icon",
            "read_file_bytes", "read_file_preview", "save_attachment", "remove_user_file",
            "begin_upload", "write_upload", "discard_upload"
        })
        {
            host.Query(name, call =>
            {
                if (call.Peer.ViewOnly && name is "browse_directories" or "browse_icon_images" or "save_attachment"
                    or "remove_user_file" or "begin_upload" or "write_upload" or "discard_upload")
                    throw new ProtocolException("view_only", "This device can only view this host.");
                if (call.Peer.SpaceId != null && name == "browse_directories")
                    throw new ProtocolException("out_of_scope", "Directory browsing is unavailable in shared spaces.");
                if (name is "begin_upload" or "write_upload" or "discard_upload")
                    _ = host.Session(call.SessionId);
                var access = new WorkspaceAccess(host, call.Peer);
                var project = name == "read_project_icon"
                    ? host.Projects.GetValueOrDefault(call.Args.Required("project_id"))?.DeepClone().AsObject()
                        ?? throw new ProtocolException("project_not_found", "Unknown project.")
                    : null;
                return Task.Run(() => Execute(host.DataDirectory, call, access, project), call.Cancel);
            });
        }
    }

    private JsonObject Execute(string dataDirectory, HostCall call, WorkspaceAccess access, JsonObject? project)
    {
        var args = call.Args;
        try
        {
            switch (call.Type)
            {
                case "browse_directories":
                    return Browse(Expand((string?)args["path"] ?? ""), icons: false);
                case "browse_icon_images":
                    return Browse(access.Read(args.Required("directory")), icons: true);
                case "read_icon_image":
                    return Bytes(Thumbnail(access.Read(args.Required("path")), 128));
                case "read_image_preview":
                    return Bytes(CachedPreview(access.Read(args.Required("path")), (int?)args["pixels"] ?? 0,
                        (bool?)args["cover"] == true, dataDirectory));
                case "read_project_icon":
                    var configured = project!["icon_path"]?.GetValue<string>();
                    var path = configured ?? access.Read(ConfiguredIcon(project.Required("root")));
                    return Bytes(Thumbnail(path, (int?)args["pixels"] ?? 0));
                case "read_file_bytes":
                case "read_file_preview":
                    long limit = call.Type == "read_file_preview" ? FilePreviewLimit : ReadLimit(args["max_bytes"]);
                    return Bytes(ReadBounded(access.Read(args.Required("path")), call.Peer.IsLocal ? limit : Math.Min(limit, NetworkLimit)));
                case "save_attachment":
                    return SaveAttachment(access, args);
                case "remove_user_file":
                    var removed = access.Attachment(args.Required("path"), file: true);
                    if (!File.Exists(removed)) throw new FileNotFoundException("The attachment no longer exists.", removed);
                    File.Delete(removed);
                    return Wire.Tag("user_file_removed");
                case "begin_upload":
                    return BeginUpload(call.SessionId, (string?)args["name"] ?? "", ReadLimit(args["size"]));
                case "write_upload":
                case "discard_upload":
                    return ContinueUpload(call);
                default:
                    throw new InvalidOperationException("Unrecognized file operation.");
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException or FormatException or ArgumentException)
        {
            throw new ProtocolException("io_error", ex.Message);
        }
    }

    internal static long ReadLimit(JsonNode? value)
    {
        if (value is null) return long.MaxValue;
        if (ulong.TryParse(value.ToString(), CultureInfo.InvariantCulture, out var limit))
            return (long)Math.Min(limit, long.MaxValue);
        throw new ProtocolException("decode_error", "A non-negative byte count is required.");
    }

    internal static byte[] ReadBounded(string path, long limit)
    {
        using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
        var length = file.Length;
        if (length > limit || length > Array.MaxLength)
            throw new ProtocolException("file_too_large", $"File exceeds the {limit} byte size limit.");
        var bytes = GC.AllocateUninitializedArray<byte>((int)length);
        file.ReadExactly(bytes);
        if (file.ReadByte() != -1) throw new IOException("The file changed while reading it.");
        return bytes;
    }

    private static JsonObject Bytes(byte[] data) => Wire.Tag("file_bytes", Convert.ToBase64String(data));

    private static string Expand(string path)
    {
        var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        path = path.Trim();
        if (path is "" or "~") path = home;
        else if (path.StartsWith("~/", StringComparison.Ordinal) || OperatingSystem.IsWindows() && path.StartsWith(@"~\", StringComparison.Ordinal))
            path = Path.Join(home, path.AsSpan(2));
        if (!Path.IsPathFullyQualified(path)) throw new IOException("An absolute host path is required.");
        return Path.GetFullPath(path);
    }

    private static JsonObject Browse(string directory, bool icons)
    {
        var folder = new DirectoryInfo(icons ? WorkspaceAccess.RealPath(directory) : Path.TrimEndingDirectorySeparator(directory));
        var entries = new JsonArray();
        foreach (var item in folder.EnumerateFileSystemInfos()
            .Where(item => item is DirectoryInfo || icons && SupportedIcon(item.Extension))
            .OrderBy(item => item is not DirectoryInfo)
            .ThenBy(item => item.Name, StringComparer.OrdinalIgnoreCase)
            .ThenBy(item => item.Name, StringComparer.Ordinal))
        {
            if (icons)
                entries.Add(new JsonObject { ["name"] = item.Name, ["path"] = item.FullName, ["is_dir"] = item is DirectoryInfo });
            else entries.Add(item.Name);
        }
        return Wire.Tag(icons ? "icon_images" : "directories", new JsonObject
        {
            ["directory"] = folder.FullName, ["parent"] = folder.Parent?.FullName, ["entries"] = entries
        });
    }

    private static JsonObject SaveAttachment(WorkspaceAccess access, JsonObject args)
    {
        var directory = access.Attachment(args.Required("dir"), file: false);
        var ext = args.Required("ext");
        if (ext.Length > 200 || !ext.All(char.IsAsciiLetterOrDigit))
            throw new ProtocolException("invalid_attachment", "Invalid attachment extension.");
        var bytes = Convert.FromBase64String((string?)args["bytes"] ?? throw new ProtocolException("invalid_attachment", "Missing bytes."));
        if (bytes.Length > AttachmentLimit) throw new ProtocolException("invalid_attachment", "Attachment exceeds 10 MiB.");
        Directory.CreateDirectory(directory);
        var path = Path.Combine(directory, $"{Guid.NewGuid():D}.{ext}");
        using (var output = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None)) output.Write(bytes);
        return Wire.Tag("saved_attachment", path);
    }

    private static void ValidateThreadName(string name)
    {
        if (name is "" or "." or ".." || name.IndexOfAny(['/', '\\', ':', '\0']) >= 0)
            throw new ProtocolException("upload_refused", "Invalid thread directory.");
    }

    private JsonObject BeginUpload(string id, string name, long size)
    {
        ValidateThreadName(id);
        if (size > UploadLimit) throw new ProtocolException("upload_refused", "The file exceeds 256 MiB.");
        var file = new string(name.Split('/', '\\')[^1]
            .Where(c => !char.IsControl(c) && !":*?\"<>|".Contains(c)).ToArray()).Trim();
        if (file is "" or "." or "..") file = "file";
        if (Encoding.UTF8.GetByteCount(file) > 200)
        {
            var bytes = Encoding.UTF8.GetBytes(file);
            var offset = bytes.Length - 200;
            while ((bytes[offset] & 0xc0) == 0x80) offset++;
            file = Encoding.UTF8.GetString(bytes, offset, bytes.Length - offset);
        }
        var day = DateTime.Today.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture);
        var folder = Path.Combine(scratchRoot, day, "uploads", id, Guid.NewGuid().ToString("D"));
        WorkspaceAccess.RequireUnder(scratchRoot, folder);
        Directory.CreateDirectory(folder);
        var path = Path.Combine(folder, file);
        using (new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None)) { }
        return Wire.Tag("upload_begun", path);
    }

    internal static string? UploadSession(string root, string path)
    {
        var parts = Path.GetRelativePath(root, path).Split(Path.DirectorySeparatorChar);
        if (parts.Length != 5 || parts[1] != "uploads" ||
            !DateOnly.TryParseExact(parts[0], "yyyy-MM-dd", CultureInfo.InvariantCulture, DateTimeStyles.None, out _) ||
            !Guid.TryParseExact(parts[3], "D", out _) || !File.Exists(path)) return null;
        WorkspaceAccess.RequireUnder(root, path);
        return parts[2];
    }

    internal static void RequireUpload(string root, string sessionId, string path)
    {
        if (UploadSession(root, path) != sessionId)
            throw new ProtocolException("upload_refused", "This upload does not belong to the thread.");
    }

    private JsonObject ContinueUpload(HostCall call)
    {
        var path = call.Args.Required("path");
        RequireUpload(scratchRoot, call.SessionId, path);
        if (call.Type == "discard_upload")
        {
            File.Delete(path);
            Directory.Delete(Path.GetDirectoryName(path)!);
            return Wire.Tag("upload_discarded");
        }
        var bytes = Convert.FromBase64String((string?)call.Args["bytes"] ?? throw new ProtocolException("upload_refused", "Missing chunk."));
        var offset = ReadLimit(call.Args["offset"]);
        using var file = new FileStream(path, FileMode.Open, FileAccess.Write, FileShare.None);
        if (offset != file.Length || offset > UploadLimit - bytes.Length)
            throw new ProtocolException("upload_refused", $"Upload is at byte {file.Length} and limited to 256 MiB.");
        file.Position = offset;
        file.Write(bytes);
        return Wire.Tag("upload_written");
    }

    internal Task CleanupAsync(string sessionId, CancellationToken cancel) => Task.Run(() =>
    {
        ValidateThreadName(sessionId);
        if (!Directory.Exists(scratchRoot)) return;
        foreach (var folder in Directory.EnumerateDirectories(scratchRoot))
        {
            cancel.ThrowIfCancellationRequested();
            if (!DateOnly.TryParseExact(Path.GetFileName(folder), "yyyy-MM-dd", CultureInfo.InvariantCulture, DateTimeStyles.None, out _)) continue;
            var uploads = Path.Combine(folder, "uploads", sessionId);
            if (!Directory.Exists(uploads)) continue;
            WorkspaceAccess.RequireUnder(scratchRoot, uploads);
            Directory.Delete(uploads, recursive: true);
        }
    }, cancel);
}

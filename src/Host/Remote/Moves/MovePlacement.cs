using System.Text;
using System.Text.Json.Nodes;
using Tcode.Remote;
using static Tcode.Host.WorkspaceAccess;

namespace Tcode.Host;

internal sealed class MovePlacement
{
    private readonly List<string> created = [];
    private bool restoreEmpty;

    internal JsonObject Project { get; init; } = null!;
    internal List<SessionState> Sessions { get; } = [];
    internal string Id => Project.Required("id");
    private string Root => Project.Required("root");

    private sealed class Mapping
    {
        private readonly List<(string From, string To)> entries = [];

        internal void Add(string from, string to) => entries.Add((from.Replace('\\', '/').TrimEnd('/'), to));

        internal string Map(string source)
        {
            var path = source.Replace('\\', '/').TrimEnd('/');
            foreach (var (from, to) in entries)
            {
                var comparison = from.Length > 1 && from[1] == ':' ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal;
                if (path.Equals(from, comparison)) return to;
                if (!path.StartsWith(from + "/", comparison)) continue;
                var rest = path[(from.Length + 1)..];
                if (rest.Split('/').Any(piece => piece is "" or ".." or "." || piece.Contains(':'))) break;
                var target = Path.GetFullPath(rest, to);
                RequireUnder(to, target);
                return target;
            }
            throw new InvalidDataException($"The transfer did not carry {source}.");
        }
    }

    internal static async Task<MovePlacement> InstallAsync(string data, MoveStage stage, string moveId, JsonObject header,
        string root, string sender, JsonObject profiles, CancellationToken cancel)
    {
        var parts = header["parts"]!.AsArray();
        await MoveArchives.VerifyAsync(stage.Folder, parts, cancel);
        var manifest = JsonNode.Parse(await File.ReadAllTextAsync(Path.Combine(stage.Folder, MoveArchives.Manifest), cancel))!.AsObject();
        if (!JsonNode.DeepEquals(manifest["threads"], header["thread_ids"]) ||
            (string?)manifest["project_name"] != header.Required("project_name") ||
            (manifest["git"] is JsonObject) != (bool)header["git"]!)
            throw new InvalidDataException("The project manifest does not match the transfer.");
        var previous = File.Exists(stage.Placement)
            ? JsonNode.Parse(await File.ReadAllTextAsync(stage.Placement, cancel))!.AsObject() : null;
        if (previous != null && (!PathComparer.Equals(previous.Required("root"), root) || !Directory.Exists(root)))
            throw new InvalidDataException("The previously installed project was moved.");
        var placement = new MovePlacement
        {
            Project = new JsonObject
            {
                ["id"] = (string?)previous?["project_id"] ?? Guid.NewGuid().ToString(),
                ["name"] = header.Required("project_name"), ["root"] = root, ["quick_chat"] = false,
                ["permission_defaults"] = new JsonObject(), ["created_at"] = RemoteProtocol.Now
            }
        };
        try
        {
            var folders = new Dictionary<string, string>(StringComparer.Ordinal);
            if (previous != null)
            {
                foreach (var (label, value) in previous["folders"]!.AsObject())
                {
                    var path = value!.GetValue<string>();
                    if (label != "root") RequireUnder(Path.Combine(data, "worktrees"), path);
                    if (!Directory.Exists(path)) throw new InvalidDataException("An installed checkout is missing.");
                    folders.Add(label, path);
                }
            }
            else folders = await placement.CodeAsync(data, stage.Folder, moveId, manifest, parts, cancel);
            var mapping = new Mapping();
            if (manifest["git"]?["checkouts"] is JsonArray checkouts)
                foreach (var item in checkouts.OfType<JsonObject>().Skip(1))
                    mapping.Add(item.Required("source_path"), folders[item.Required("label")]);
            mapping.Add(manifest.Required("source_root"), root);
            var files = Path.Combine(stage.Folder, "threads");
            RequireUnder(stage.Folder, files);
            if (Directory.Exists(files)) Directory.Delete(files, true);
            Directory.CreateDirectory(files);
            await MoveTar.ExtractAsync(Path.Combine(stage.Folder, MoveArchives.Threads), files, cancel);
            foreach (var id in RemoteProtocol.Strings(manifest["threads"]))
            {
                var folder = Path.Combine(files, MoveArchives.Safe(id));
                var session = await placement.SessionAsync(id, folder, sender, mapping, profiles, cancel);
                if (previous == null)
                {
                    placement.InstallFolder(data, folder, "attachments", "attachments", id);
                    placement.InstallFolder(data, folder, "write-journal", "write-journals", id);
                }
                placement.Sessions.Add(session);
            }
            if (previous == null)
            {
                var saved = new JsonObject();
                foreach (var (key, path) in folders) saved[key] = path;
                var receipt = new JsonObject { ["project_id"] = placement.Id, ["root"] = root, ["folders"] = saved };
                await PrivateFile.WriteAsync(stage.Placement, receipt.ToJsonString(), cancel);
            }
            return placement;
        }
        catch
        {
            placement.Rollback();
            throw;
        }
    }

    private async Task<Dictionary<string, string>> CodeAsync(string data, string dir, string id,
        JsonObject manifest, JsonArray parts, CancellationToken cancel)
    {
        if (Directory.Exists(Root))
        {
            Directory.Delete(Root, recursive: false);
            restoreEmpty = true;
        }
        ClaimFolder(Root, created);
        if (manifest["git"] is not JsonObject git)
        {
            await MoveTar.ExtractAsync(Path.Combine(dir, MoveArchives.Plain), Root, cancel, links: true);
            return new() { ["root"] = Root };
        }
        var folders = await MoveGit.RestoreAsync(id, data, Root, Path.Combine(dir, MoveArchives.Bundle), git, created, cancel);
        if (parts.Any(part => (string?)part?["name"] == MoveArchives.Ignored))
            await MoveTar.ExtractAsync(Path.Combine(dir, MoveArchives.Ignored), Root, cancel, checkouts: folders);
        return folders;
    }

    private async Task<SessionState> SessionAsync(string id, string folder, string from, Mapping paths,
        JsonObject profiles, CancellationToken cancel)
    {
        var meta = JsonNode.Parse(await File.ReadAllTextAsync(Path.Combine(folder, "meta.json"), cancel))!.AsObject();
        if (meta.Required("id") != id) throw new InvalidDataException("The thread does not match its announced identifier.");
        var cwd = meta.Required("cwd");
        meta["cwd"] = paths.Map(cwd);
        if (meta["worktree"] is JsonObject checkout)
            checkout["root_project_path"] = paths.Map(checkout.Required("root_project_path"));
        if (meta["other_worktrees"] is JsonArray others)
            foreach (var other in others.OfType<JsonObject>())
            {
                other["path"] = paths.Map(other.Required("path"));
                other["root_project_path"] = paths.Map(other.Required("root_project_path"));
            }
        meta["project_id"] = Id;
        meta["moved_from"] ??= cwd;
        meta.Remove("resume_cursor");
        meta.Remove("pending_fork");
        meta.Remove("session_transfer_from");
        if ((string?)meta["profile_id"] is string profile && (string?)meta["provider"] is string provider &&
            profile != ProviderCapabilities.Builtin(provider) && (string?)profiles[profile]?["kind"] != provider)
            meta.Remove("profile_id");
        var session = new SessionState(id) { Meta = meta };
        using var reader = new StreamReader(Path.Combine(folder, "events.jsonl"), new UTF8Encoding(false, true));
        while (await reader.ReadLineAsync(cancel) is string line)
        {
            var record = LegacyCodec.ParseRecord(Encoding.UTF8.GetBytes(line));
            if (record["missing_blobs"] is JsonArray) throw new InvalidDataException("An incoming history has missing images.");
            session.Records.Add(record);
        }
        session.Records.Add(new JsonObject
        {
            ["ts"] = Wire.Now, ["event"] = new AgentEvent(AgentKind.ThreadMoved,
                new JsonObject { ["from_machine_name"] = from }).ToJson()
        });
        return session;
    }

    private void InstallFolder(string data, string from, string part, string target, string id)
    {
        var source = Path.Combine(from, part);
        if (!Directory.Exists(source)) return;
        var destination = Path.Combine(data, target, id);
        RequireUnder(data, destination);
        Directory.CreateDirectory(Path.GetDirectoryName(destination)!);
        Directory.Move(source, destination);
        created.Add(destination);
    }

    internal static void ClaimFolder(string destination, List<string> created)
    {
        var parent = Directory.CreateDirectory(Path.GetDirectoryName(destination)!).FullName;
        var empty = Directory.CreateDirectory(Path.Combine(parent, ".tcode-arrival-" + Guid.NewGuid().ToString("N")));
        try { Directory.Move(empty.FullName, destination); }
        catch { empty.Delete(); throw; }
        created.Add(destination);
    }

    private void Rollback()
    {
        foreach (var path in created.AsEnumerable().Reverse())
        {
            try { if (Directory.Exists(path)) Directory.Delete(path, recursive: true); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            { System.Diagnostics.Trace.TraceError("Cannot remove incomplete project folder: {0}", error.Message); }
        }
        if (restoreEmpty) Directory.CreateDirectory(Root);
    }
}

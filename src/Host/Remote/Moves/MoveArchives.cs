using System.Formats.Tar;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using Tcode.Remote;
using static Tcode.Host.WorkspaceAccess;

namespace Tcode.Host;

internal sealed record MoveThread(JsonObject Meta, JsonObject[] Records)
{
    internal string Id => Meta.Required("id");
}

internal static class MoveArchives
{
    // Git stores loose objects as read-only on Windows. Remove only files
    // owned by this transfer. Never follow a junction or symlink into a checkout.
    internal static void RemoveStaging(string path)
    {
        var root = new DirectoryInfo(path);
        if (!root.Exists) return;
        if (OperatingSystem.IsWindows() && (root.Attributes & FileAttributes.ReparsePoint) == 0)
        {
            var options = new EnumerationOptions
            {
                AttributesToSkip = FileAttributes.ReparsePoint, RecurseSubdirectories = true, IgnoreInaccessible = false
            };
            foreach (var file in root.EnumerateFiles("*", options))
                if (file.IsReadOnly) file.IsReadOnly = false;
        }
        root.Delete(recursive: true);
    }

    internal const int ChunkSize = 1024 * 1024;
    internal const string Manifest = "manifest.json", Bundle = "code.bundle", Plain = "code.tar",
        Ignored = "ignored.tar", Threads = "threads.tar";
    private static readonly string[] Folders = ["attachments", "write-journals"];

    internal static string Safe(string id)
    {
        if (id.Length is 0 or > 128 || id is "." or ".." || id.Any(c => !(char.IsAsciiLetterOrDigit(c) || c is '-' or '_' or '.')))
            throw new ProtocolException("invalid_move", "The transfer contains an invalid file or thread identifier.");
        return id;
    }

    internal static string Location(string data, string id, bool incoming)
    {
        var path = Path.Combine(data, "moves", incoming ? "in" : "out", Safe(id));
        RequireUnder(data, path);
        return path;
    }

    internal static void CheckParts(JsonArray parts, bool git)
    {
        var required = new HashSet<string> { Manifest, Threads, git ? Bundle : Plain };
        var known = new HashSet<string>();
        foreach (var item in parts)
        {
            if (item is not JsonObject part || part["name"] is not JsonValue || part["size"] is not JsonValue
                || part["sha256"] is not JsonValue) throw new InvalidDataException("Malformed move parts.");
            var name = part.Required("name");
            if (!known.Add(name) || !required.Remove(name) && (!git || name != Ignored) ||
                part["size"]!.GetValue<long>() < 0 || !RemoteProtocol.ValidId(part.Required("sha256")))
                throw new InvalidDataException("Invalid move part.");
        }
        if (required.Count > 0) throw new InvalidDataException("Missing move part.");
    }

    internal static async Task VerifyAsync(string folder, JsonArray parts, CancellationToken cancel)
    {
        foreach (var part in parts.OfType<JsonObject>())
        {
            var path = Path.Combine(folder, part.Required("name"));
            RequireUnder(folder, path);
            await using var file = File.OpenRead(path);
            if (file.Length != (long)part["size"]! || !Convert.ToHexStringLower(await SHA256.HashDataAsync(file, cancel))
                .Equals(part.Required("sha256"), StringComparison.OrdinalIgnoreCase))
                throw new InvalidDataException($"Incomplete or damaged {part.Required("name")}.");
        }
    }

    internal static async Task<JsonArray?> BuiltAsync(string output, CancellationToken cancel)
    {
        var path = Path.Combine(output, "parts.json");
        if (!File.Exists(path)) return null;
        RequireUnder(output, path);
        var parts = JsonNode.Parse(await File.ReadAllTextAsync(path, cancel))!.AsArray();
        CheckParts(parts, parts.Any(p => (string?)p?["name"] == Bundle));
        await VerifyAsync(output, parts, cancel);
        return parts;
    }

    internal static async Task<JsonArray> PrepareAsync(string data, JsonObject journal, MoveThread[] sessions, CancellationToken cancel)
    {
        var id = journal.Required("move_id");
        var output = Location(data, id, false);
        var root = journal.Required("project_root");
        if (Within(root, data)) throw new InvalidDataException("The project contains the active Tcode profile.");
        var existing = await BuiltAsync(output, cancel);
        if (existing != null) return existing;
        if (Directory.Exists(output)) RemoveStaging(output);
        var scratch = Path.Combine(output, "scratch");
        ProfilePaths.CreatePrivateDirectory(output);
        Directory.CreateDirectory(scratch);
        var preview = await MoveGit.InspectAsync(root, sessions.Select(s => s.Meta).ToArray(), cancel);
        if (preview.Blockers.Count != 0) throw new ProtocolException("move_blocked", preview.Blockers.ToJsonString());
        var manifest = new JsonObject
        {
            ["project_name"] = journal.Required("project_name"), ["source_root"] = root, ["git"] = null,
            ["threads"] = RemoteProtocol.Array(sessions.Select(s => s.Id))
        };
        var names = new List<string> { Manifest };
        if (preview.Git)
        {
            manifest["git"] = await MoveGit.BundleAsync(id, scratch, Path.Combine(output, Bundle), preview.Checkouts, cancel);
            names.Add(Bundle);
            if ((bool?)journal["include_ignored"] == true && preview.Ignored.Any())
            {
                await MoveTar.WriteAsync(Path.Combine(output, Ignored), tar => MoveTar.IgnoredAsync(tar, preview.Checkouts, cancel));
                names.Add(Ignored);
            }
        }
        else
        {
            await MoveTar.WriteAsync(Path.Combine(output, Plain), tar => MoveTar.TreeAsync(tar, root, "", true, cancel));
            names.Add(Plain);
        }
        await MoveTar.WriteAsync(Path.Combine(output, Threads), tar => WriteThreadsAsync(data, sessions, tar, scratch, cancel));
        names.Add(Threads);
        await PrivateFile.WriteAsync(Path.Combine(output, Manifest), manifest.ToJsonString(), cancel);
        RemoveStaging(scratch);
        var parts = new JsonArray();
        foreach (var name in names)
        {
            await using var file = File.OpenRead(Path.Combine(output, name));
            parts.Add(new JsonObject
            {
                ["name"] = name, ["size"] = file.Length, ["sha256"] = Convert.ToHexStringLower(await SHA256.HashDataAsync(file, cancel))
            });
        }
        await PrivateFile.WriteAsync(Path.Combine(output, "parts.json"), parts.ToJsonString(), cancel);
        return parts;
    }

    private static async Task WriteThreadsAsync(string data, MoveThread[] sessions, TarWriter tar, string scratch, CancellationToken cancel)
    {
        foreach (var session in sessions)
        {
            var id = Safe(session.Id);
            var metadata = Path.Combine(scratch, "meta.json");
            await File.WriteAllTextAsync(metadata, session.Meta.ToJsonString(), cancel);
            await tar.WriteEntryAsync(metadata, $"{id}/meta.json", cancel);
            var events = Path.Combine(scratch, "events.jsonl");
            await using (var writer = new StreamWriter(events, false, new UTF8Encoding(false)))
            {
                foreach (var row in session.Records)
                {
                    cancel.ThrowIfCancellationRequested();
                    if (row["missing_blobs"] is JsonArray) throw new InvalidDataException("Restore missing history images before moving this project.");
                    await writer.WriteLineAsync(row.ToJsonString().AsMemory(), cancel);
                }
            }
            await tar.WriteEntryAsync(events, $"{id}/events.jsonl", cancel);
            foreach (var folder in Folders)
            {
                var files = Path.Combine(data, folder, id);
                RequireUnder(data, files);
                if (Directory.Exists(files)) await MoveTar.TreeAsync(tar, files, $"{id}/{(folder == "attachments" ? folder : "write-journal")}/", false, cancel);
            }
        }
    }
}

using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed class AntigravityJournal(string dataDirectory, string sessionId)
{
    private sealed record Change(string? Before, string After);
    private readonly string directory = Location(dataDirectory, sessionId);
    private readonly HashSet<(string Checkpoint, string File)> recorded = [];
    private Task pending = Task.CompletedTask;
    private bool loaded;

    private static string Location(string root, string id)
    {
        if (!AccountFiles.FileName(id)) throw new InvalidDataException("Invalid session directory.");
        return Path.Combine(root, "write-journals", id);
    }

    private static string Digest(byte[] bytes) => Convert.ToHexStringLower(SHA256.HashData(bytes));

    private static string BlobPath(string directory, string name)
    {
        if (name.Length != 64 || !name.All(char.IsAsciiHexDigit)) throw new InvalidDataException("Invalid file revision identifier.");
        var blob = new FileInfo(Path.Combine(directory, "blobs", name));
        if (blob.LinkTarget is not null || blob.Directory?.LinkTarget is not null) throw new IOException("Unexpected link in the write journal.");
        return blob.FullName;
    }

    private static List<JsonObject> ReadIndex(string path)
    {
        var file = new FileInfo(path);
        if (file.LinkTarget is not null || file.Directory?.LinkTarget is not null || file.Directory?.Parent?.LinkTarget is not null)
            throw new IOException("Unexpected link in the write journal.");
        return file.Exists ? File.ReadLines(path).Select(ParseObject).OfType<JsonObject>().ToList() : [];
    }

    internal Task RecordAsync(string checkpoint, string path, string? before, string after, bool checkDisk)
    {
        var previous = pending;
        return pending = Task.Run(async () =>
        {
            try { await previous; }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidDataException) { }
            var file = new FileInfo(path);
            if (file.LinkTarget is not null || checkDisk && !file.Exists) return;
            var bytes = Encoding.UTF8.GetBytes(after);
            if (checkDisk && !bytes.AsSpan().SequenceEqual(File.ReadAllBytes(path))) return;
            var index = Path.Combine(directory, "index.jsonl");
            if (!loaded)
            {
                foreach (var entry in ReadIndex(index))
                    if (entry["before"] is not null && entry.Text("checkpoint") is { } id && entry.Text("path") is { } original)
                        recorded.Add((id, original));
                loaded = true;
            }
            AccountFiles.CreatePrivateDirectory(directory);
            var next = new JsonObject { ["checkpoint"] = checkpoint, ["path"] = file.FullName, ["after"] = Digest(bytes) };
            var key = (checkpoint, file.FullName);
            if (!recorded.Contains(key))
            {
                if (before is null) next["before"] = "absent";
                else
                {
                    var hash = Digest(Encoding.UTF8.GetBytes(before));
                    var blob = BlobPath(directory, hash);
                    AccountFiles.CreatePrivateDirectory(Path.GetDirectoryName(blob)!);
                    if (!File.Exists(blob)) await PrivateFile.WriteAsync(blob, before, CancellationToken.None);
                    next["before"] = new JsonObject { ["blob"] = hash };
                }
            }
            var options = new FileStreamOptions { Mode = FileMode.Append, Access = FileAccess.Write, Share = FileShare.Read };
            if (!OperatingSystem.IsWindows()) options.UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite;
            using var stream = new FileStream(index, options);
            stream.Write(Encoding.UTF8.GetBytes(next.ToJsonString() + "\n"));
            stream.Flush(true);
            recorded.Add(key);
        });
    }

    internal Task FlushAsync() => pending;

    internal static Task<AgentEvent> RewindAsync(string dataDirectory, string sessionId, SessionCommand command, CancellationToken cancel)
        => Task.Run(async () =>
        {
            bool preview = command.Kind == SessionVerb.PreviewRewind;
            var id = command.Fields.Required("checkpoint_id");
            string mode = command.Fields.Required("mode");
            var fields = new JsonObject { ["checkpoint_id"] = id, ["mode"] = mode };
            var targets = command.Fields.Strings("checkpoints").Append(id).ToHashSet();
            try
            {
                var result = mode == "conversation" ? new JsonObject { ["files"] = new JsonObject { ["files"] = new JsonArray() } }
                    : await EvaluateAsync(Location(dataDirectory, sessionId), targets, !preview, cancel);
                if (preview)
                {
                    fields["result"] = Wire.Tag("ready", result);
                    return new AgentEvent(AgentKind.RewindPreviewed, fields);
                }
                if (mode != "conversation") fields["files"] = result["files"]!.DeepClone();
                fields["later_history"] = "truncated";
                fields["prefill"] = null;
                return new AgentEvent(AgentKind.RewindCompleted, fields);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidDataException or ArgumentException)
            {
                var failure = new JsonObject { ["reason"] = "other", ["detail"] = e.Message };
                if (preview) fields["result"] = Wire.Tag("refused", failure);
                else fields["failure"] = failure;
                return new AgentEvent(preview ? AgentKind.RewindPreviewed : AgentKind.RewindFailed, fields);
            }
        }, cancel);

    private static async Task<JsonObject> EvaluateAsync(string directory, HashSet<string> checkpoints, bool apply, CancellationToken cancel)
    {
        string index = Path.Combine(directory, "index.jsonl");
        var entries = ReadIndex(index);
        var first = entries.FindIndex(row => row.Text("checkpoint") is { } id && checkpoints.Contains(id));
        var files = new JsonArray();
        var conflicts = new JsonArray();
        var result = new JsonObject { ["files"] = new JsonObject { ["files"] = files }, ["conflicts"] = conflicts };
        if (first < 0) return result;
        var changes = new SortedDictionary<string, Change>(OperatingSystem.IsWindows() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal);
        foreach (var row in entries.Skip(first))
        {
            if (row.Text("path") is not { } path || row.Text("after") is not { } after) continue;
            if (!Path.IsPathFullyQualified(path)) throw new InvalidDataException("A recorded file path is not absolute.");
            if (changes.TryGetValue(path, out var prior)) changes[path] = prior with { After = after };
            else if (row.Text("before") == "absent") changes[path] = new(null, after);
            else if (row.Object("before").Text("blob") is { } name) changes[path] = new(name, after);
        }
        var actions = new List<(string Path, string? Blob)>();
        foreach (var (path, change) in changes)
        {
            cancel.ThrowIfCancellationRequested();
            var file = new FileInfo(path);
            string? status = null;
            if (file.LinkTarget is not null || Directory.Exists(path)) status = "other";
            else
            {
                try
                {
                    var current = file.Exists ? Digest(File.ReadAllBytes(path)) : null;
                    if (current == change.Before) continue;
                    if (current != change.After) status = current is null ? "deleted_externally" : "modified_externally";
                }
                catch (Exception e) when (!apply && e is IOException or UnauthorizedAccessException) { status = "other"; }
            }
            files.Add(new JsonObject { ["path"] = path });
            if (status is not null) conflicts.Add(new JsonObject { ["path"] = path, ["kind"] = status });
            if (!apply) continue;
            if (status == "other") throw new IOException($"Cannot restore a directory or symbolic link. {path}");
            if (change.Before is { } name && Digest(File.ReadAllBytes(BlobPath(directory, name))) != name)
                throw new InvalidDataException($"The saved revision of {path} is corrupt.");
            actions.Add((path, change.Before));
        }
        if (!apply) return result;
        cancel.ThrowIfCancellationRequested();
        foreach (var (path, revision) in actions)
        {
            if (revision is null) File.Delete(path);
            else
            {
                Directory.CreateDirectory(Path.GetDirectoryName(path)!);
                File.WriteAllBytes(path, File.ReadAllBytes(BlobPath(directory, revision)));
            }
        }
        var keep = entries.Take(first).ToList();
        var kept = keep.Select(row => row.Object("before").Text("blob")).OfType<string>().ToHashSet();
        await PrivateFile.WriteAsync(index, string.Concat(keep.Select(row => row.ToJsonString() + "\n")), CancellationToken.None);
        foreach (var obsolete in entries.Skip(first).Select(row => row.Object("before").Text("blob")).OfType<string>().Except(kept))
            try { File.Delete(BlobPath(directory, obsolete)); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidDataException)
            { Console.Error.WriteLine($"Could not remove a superseded revision. {e.Message}"); }
        return result;
    }
}

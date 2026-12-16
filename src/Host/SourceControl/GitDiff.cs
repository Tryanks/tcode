using System.Globalization;
using System.Text;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal static class GitDiff
{
    private const int PatchLimit = 200 * 1024;
    private const int TextBudget = 6 * 1024 * 1024;
    private static readonly UTF8Encoding StrictUtf8 = new(false, true);

    private sealed record Delta(string Before, string After, string Kind, string OldId, string NewId,
        string? Patch, bool TextFile);

    internal static async Task<JsonObject> LoadAsync(string directory, string scope, string? selectedBase, bool ignoreWhitespace,
        CancellationToken cancel)
    {
        var changes = new JsonArray();
        var texts = new JsonArray();
        var branches = new JsonArray();
        var result = new JsonObject
        {
            ["changes"] = changes, ["texts"] = texts, ["truncated"] = false, ["error"] = null,
            ["branches"] = branches, ["base"] = null
        };
        try
        {
            var current = new GitProcess(directory, cancel);
            var root = await current.RootAsync() ?? throw new ProtocolException("git_failed", "Not a Git repository.");
            var git = new GitProcess(root, cancel);
            var prefix = Path.GetRelativePath(root, directory);
            var local = await git.BranchesAsync();
            foreach (var name in local) branches.Add(name);
            var remote = await git.OptionalAsync("symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD");
            if (remote != null && !local.Contains(remote)) branches.Add(remote);
            var head = await git.OptionalAsync("rev-parse", "--verify", "HEAD");
            var args = new List<string> { "-c", "core.quotepath=false", "diff", "--raw", "--abbrev=64", "-z", "--patch",
                "--no-ext-diff", "--no-textconv", "--no-color", "--find-renames", "--src-prefix=a/", "--dst-prefix=b/" };
            if (ignoreWhitespace) args.Add("-w");
            var compare = new List<string>(args);
            switch (scope)
            {
                case "branch":
                    selectedBase = !string.IsNullOrWhiteSpace(selectedBase) ? selectedBase :
                        remote ?? new[] { "main", "master" }.FirstOrDefault(local.Contains) ?? local.FirstOrDefault() ?? "HEAD";
                    result["base"] = selectedBase;
                    var revision = await git.ResolveAsync(selectedBase);
                    compare.Add(await git.ReadAsync("merge-base", revision, "HEAD"));
                    compare.Add(head ?? "HEAD");
                    break;
                case "working_tree":
                    compare.Add(head ?? await git.ReadAsync("hash-object", "-t", "tree", "--stdin"));
                    break;
                default:
                    throw new ProtocolException("invalid_scope", "Expected working_tree or branch.");
            }
            compare.Add("--");
            if (prefix != ".") compare.Add(":(top,literal)" + prefix);
            var deltas = new List<Delta>();
            var remaining = PatchLimit;
            var diff = (await git.RunAsync([.. compare], 4 * 1024 * 1024)).RequireSuccess("git diff");
            var truncated = Append(diff, deltas, ref remaining);
            if (scope == "working_tree" && !truncated)
            {
                var untracked = await current.ReadAsync("ls-files", "-z", "--others", "--exclude-standard");
                foreach (var file in untracked.Split('\0', StringSplitOptions.RemoveEmptyEntries))
                {
                    if (remaining == 0) { truncated = true; break; }
                    var relative = Path.GetRelativePath(root, Path.Join(directory, file)).Replace(Path.DirectorySeparatorChar, '/');
                    var patch = await git.RunAsync([.. args, "--no-index", "--", "/dev/null", relative], remaining + 8192);
                    if (patch.ExitCode != 1) patch.RequireSuccess("git diff --no-index");
                    if (Append(patch, deltas, ref remaining)) { truncated = true; break; }
                }
            }
            var blobIds = deltas.Where(d => d.TextFile).SelectMany(delta =>
                scope == "branch" ? new[] { delta.OldId, delta.NewId } : new[] { delta.OldId });
            var blobs = await LoadBlobsAsync(git, blobIds);
            var budget = TextBudget;
            foreach (var delta in deltas)
            {
                cancel.ThrowIfCancellationRequested();
                var path = Path.GetFullPath(delta.After, root);
                if (!WorkspaceAccess.Within(directory, path)) continue;
                changes.Add(new JsonObject { ["path"] = path, ["kind"] = delta.Kind, ["diff"] = delta.Patch });
                var before = blobs.GetValueOrDefault(delta.OldId);
                var after = !delta.TextFile || delta.Kind == "delete" ? null
                    : scope == "branch" ? blobs.GetValueOrDefault(delta.NewId) : ReadText(path, directory);
                var item = new JsonObject { ["old"] = before, ["new"] = after };
                var size = Encoding.UTF8.GetByteCount(item.ToJsonString());
                if (size <= budget)
                {
                    budget -= size;
                    texts.Add(item);
                }
                else
                {
                    texts.Add(new JsonObject { ["old"] = null, ["new"] = null });
                    truncated = true;
                }
            }
            result["truncated"] = truncated;
        }
        catch (Exception ex) when (ex is ProtocolException or IOException or UnauthorizedAccessException)
        {
            result["error"] = ex.Message;
        }
        return Wire.Tag("git_diff", result);
    }

    private static bool Append(CommandOutput output, List<Delta> target, ref int remaining)
    {
        if (output.Data.Length == 0) return false;
        var data = output.Data.AsSpan();
        var divider = data.IndexOf("\0\0"u8);
        if (divider < 0) return true;
        var fields = Encoding.UTF8.GetString(data[..divider]).Split('\0');
        var patch = data[(divider + 2)..];
        var truncated = output.Truncated || patch.Length > remaining;
        patch = patch[..Math.Min(remaining, patch.Length)];
        remaining -= patch.Length;
        for (var i = 0; i < fields.Length && !patch.IsEmpty;)
        {
            var metadata = fields[i++].Split(' ');
            if (metadata.Length < 5 || i == fields.Length) return true;
            var code = metadata[^1][0];
            var oldPath = fields[i++];
            var newPath = code is 'R' or 'C' && i < fields.Length ? fields[i++] : oldPath;
            var boundary = patch.IndexOf("\ndiff --"u8);
            var bytes = boundary < 0 ? patch.Length : boundary + 1;
            var section = Encoding.UTF8.GetString(patch[..bytes]);
            patch = patch[bytes..];
            var kind = code switch { 'A' or 'C' => "create", 'D' => "delete", 'R' => "rename", _ => "modify" };
            target.Add(new(oldPath, newPath, kind, metadata[^3], metadata[^2], section,
                !section.Contains("\nBinary files ", StringComparison.Ordinal) && !section.Contains("\nGIT binary patch", StringComparison.Ordinal)
                && !metadata[0].EndsWith("160000", StringComparison.Ordinal) && metadata[1] != "160000"));
        }
        return truncated;
    }

    private static string? ReadText(string path, string directory)
    {
        try
        {
            WorkspaceAccess.RequireUnder(directory, path);
            if (!File.Exists(path)) return null;
            return Decode(HostFiles.ReadBounded(path, HostFiles.FilePreviewLimit));
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ProtocolException) { return null; }
    }

    private static string? Decode(ReadOnlySpan<byte> data)
    {
        if (data.Contains((byte)0)) return null;
        try { return StrictUtf8.GetString(data); }
        catch (DecoderFallbackException) { return null; }
    }

    private static async Task<Dictionary<string, string>> LoadBlobsAsync(GitProcess git, IEnumerable<string> source)
    {
        var ids = source.Where(id => id.Length is 40 or 64 && id.Any(c => c != '0') && id.All(char.IsAsciiHexDigit))
            .Distinct().ToArray();
        var results = new Dictionary<string, string>();
        if (ids.Length == 0) return results;
        var check = (await git.RunAsync(["cat-file", "--batch-check"], input: Lines(ids))).RequireSuccess("git cat-file");
        var requested = new List<string>();
        var budget = TextBudget;
        foreach (var row in check.Text.Split('\n', StringSplitOptions.RemoveEmptyEntries))
        {
            if (row.Split(' ') is not [var id, "blob", var size] ||
                !int.TryParse(size, CultureInfo.InvariantCulture, out var count) || count < 0 ||
                count > Math.Min(HostFiles.FilePreviewLimit, budget)) continue;
            requested.Add(id);
            budget -= count;
        }
        if (requested.Count == 0) return results;
        var response = (await git.RunAsync(["cat-file", "--batch"], input: Lines(requested))).RequireSuccess("git cat-file");
        var payload = response.Data.AsSpan();
        while (!payload.IsEmpty)
        {
            var end = payload.IndexOf((byte)'\n');
            if (end < 0) break;
            var header = Encoding.ASCII.GetString(payload[..end]);
            payload = payload[(end + 1)..];
            if (header.Split(' ') is not [var id, "blob", var length] ||
                !int.TryParse(length, CultureInfo.InvariantCulture, out var count) || count < 0 || count >= payload.Length) break;
            if (Decode(payload[..count]) is { } text) results[id] = text;
            payload = payload[(count + 1)..];
        }
        return results;

        static byte[] Lines(IEnumerable<string> lines) => Encoding.ASCII.GetBytes(string.Join('\n', lines) + "\n");
    }
}

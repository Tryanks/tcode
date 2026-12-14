using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;

namespace Tcode.Host.Forges;

internal sealed record ReviewFile(string Path, string? Previous, string Kind, long? Additions, long? Deletions,
    JsonObject Patch, string? Url, string? Revision)
{
    internal JsonObject ToJson() => new()
    {
        ["path"] = Path, ["previous_path"] = Previous, ["kind"] = Kind, ["additions"] = Additions,
        ["deletions"] = Deletions, ["patch"] = Patch.DeepClone(), ["url"] = Url
    };

    internal string Version(string fallback)
    {
        if (Revision != null) return Revision;
        if (Patch.Field("type") != "hunks") return fallback;
        return Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(Patch.Required("content"))));
    }

    internal static JsonObject DecodePatch(string? source, bool binary = false, bool tooLarge = false)
    {
        if (binary || source?.StartsWith("Binary files ", StringComparison.Ordinal) == true) return Wire.Tag("binary");
        if (tooLarge || source != null && Encoding.UTF8.GetByteCount(source) > 1024 * 1024) return Wire.Tag("oversized");
        return string.IsNullOrEmpty(source) ? Wire.Tag("withheld") : Wire.Tag("hunks", source);
    }

    internal static JsonObject DecodeText(ReadOnlySpan<byte> source)
    {
        if (source.Length > 1024 * 1024) return Wire.Tag("oversized");
        if (source.Contains((byte)0)) return Wire.Tag("binary");
        try { return Wire.Tag("text", new UTF8Encoding(false, true).GetString(source)); }
        catch (DecoderFallbackException) { return Wire.Tag("binary"); }
    }

    internal static JsonObject Base64Text(string? base64)
    {
        if (base64 == null) return Wire.Tag("missing");
        try { return DecodeText(Convert.FromBase64String(base64)); }
        catch (FormatException) { throw new ForgeFailure("failed", "The host returned invalid file contents."); }
    }

    private static (int First, int Count)? Range(string part, char sign)
    {
        if (!part.StartsWith(sign)) return null;
        var pieces = part[1..].Split(',');
        int count = 1;
        if (pieces.Length > 2 || !int.TryParse(pieces[0], out var first) || first < 0 ||
            pieces.Length == 2 && !int.TryParse(pieces[1], out count)) return null;
        return (first, count);
    }

    private static (int First, int Count)? Header(string line, string side)
    {
        if (!line.StartsWith("@@ ", StringComparison.Ordinal)) return null;
        var ranges = line.Split(' ', 4, StringSplitOptions.RemoveEmptyEntries);
        if (ranges.Length < 3) return null;
        return side == "old" ? Range(ranges[1], '-') : Range(ranges[2], '+');
    }

    internal bool InHunk(string side, long start, long end)
    {
        if (Patch.Field("type") != "hunks" || start <= 0 || end < start || side is not ("old" or "new")) return false;
        return Patch.Text("content").Split('\n').Any(line =>
            Header(line, side) is { } range && range.First <= start && end < (long)range.First + range.Count);
    }

    internal (int? Old, int? New, string Text)? Line(string side, long lineNumber)
    {
        int old = 0, current = 0;
        foreach (var line in Patch.Text("content").Split('\n'))
        {
            if (Header(line, "old") is { } left && Header(line, "new") is { } right)
            {
                old = left.First;
                current = right.First;
                continue;
            }
            if (line.Length == 0 || line.StartsWith('\\')) continue;
            int? oldLine = line.StartsWith('+') ? null : old++;
            int? newLine = line.StartsWith('-') ? null : current++;
            if ((side == "old" ? oldLine : newLine) == lineNumber) return (oldLine, newLine, line);
        }
        return null;
    }

    internal static Dictionary<string, (string? Version, JsonObject Patch)> SplitDiff(string diff)
    {
        var patches = new Dictionary<string, (string?, JsonObject)>(StringComparer.Ordinal);
        string? path = null, version = null;
        var body = new StringBuilder();
        bool binary = false;
        void Save()
        {
            if (path != null) patches[path] = (version, DecodePatch(body.ToString().TrimEnd('\n'), binary));
        }
        foreach (var line in diff.Split('\n'))
        {
            if (line.StartsWith("diff --git ", StringComparison.Ordinal))
            {
                Save();
                var separator = line.LastIndexOf(" b/", StringComparison.Ordinal);
                path = separator < 0 ? null : line[(separator + 3)..];
                body.Clear();
                version = null;
                binary = false;
            }
            else if (body.Length != 0 || line.StartsWith("@@ ", StringComparison.Ordinal)) body.Append(line).Append('\n');
            else if (line.StartsWith("rename to ", StringComparison.Ordinal)) path = line[10..];
            else if (line.StartsWith("+++ b/", StringComparison.Ordinal)) path = line[6..];
            else if (line.StartsWith("Binary files ", StringComparison.Ordinal) || line == "GIT binary patch") binary = true;
            else if (line.StartsWith("index ", StringComparison.Ordinal))
                version = line.Split(' ').ElementAtOrDefault(1)?.Split("..").ElementAtOrDefault(1);
        }
        Save();
        return patches;
    }
}

internal sealed record ReviewPage(string Base, string Head, List<ReviewFile> Files, int? Next, bool Complete, long? Changed)
{
    internal JsonObject ToJson()
    {
        var files = new JsonArray();
        int budget = 12 * 1024 * 1024;
        foreach (var file in Files)
        {
            var row = file.ToJson();
            if (file.Patch.Field("type") == "hunks")
            {
                var size = Encoding.UTF8.GetByteCount(file.Patch.ToJsonString());
                if (size > budget) row["patch"] = Wire.Tag("oversized");
                else budget -= size;
            }
            files.Add(row);
        }
        return new JsonObject
        {
            ["base"] = Base, ["head"] = Head, ["files"] = files,
            ["next_cursor"] = Next?.ToString(CultureInfo.InvariantCulture), ["complete"] = Complete, ["changed_files"] = Changed
        };
    }

    internal ReviewFile? Find(JsonObject anchor) => Files.FirstOrDefault(file => file.Path == anchor.Field("path"));
    internal bool InDiff(JsonObject anchor) => Find(anchor)?.InHunk(anchor.Text("side"),
        anchor.CountValue("start_line") ?? 0, anchor.CountValue("end_line") ?? 0) == true;
    internal string Revision(JsonObject anchor) => anchor.Field("side") == "old" ? Base : Head;
    internal static ForgeFailure ChangedHead() => new("head_changed", "The pull request's head changed.");
}

internal sealed class ViewedMarks(string directory) : IDisposable
{
    private readonly string path = Path.Combine(directory, "viewed-marks.json");
    private readonly SemaphoreSlim gate = new(1, 1);
    private JsonObject? marks;

    private async Task<JsonObject> ReadAsync(CancellationToken cancel)
    {
        if (marks != null) return marks;
        if (!File.Exists(path)) return marks = [];
        await using var stream = File.OpenRead(path);
        return marks = (await JsonNode.ParseAsync(stream, cancellationToken: cancel))?.AsObject() ?? [];
    }

    internal async Task<JsonObject> StatesAsync(string account, PullKey key, ReviewPage page, CancellationToken cancel)
    {
        await gate.WaitAsync(cancel);
        try
        {
            var stored = (await ReadAsync(cancel))[account]?[key.ToString()];
            var pairs = new JsonArray();
            foreach (var file in page.Files.OrderBy(file => file.Path, StringComparer.Ordinal))
            {
                var held = stored.Field(file.Path);
                pairs.Add(new JsonArray(file.Path, held == null ? "unviewed" : held == file.Version(page.Head) ? "viewed" : "dismissed"));
            }
            return new JsonObject { ["files"] = pairs, ["complete"] = page.Complete };
        }
        finally { gate.Release(); }
    }

    internal async Task SetAsync(string account, PullKey key, ReviewPage page, string[] paths, bool viewed, CancellationToken cancel)
    {
        await gate.WaitAsync(cancel);
        try
        {
            var data = (await ReadAsync(cancel)).DeepClone().AsObject();
            data[account] ??= new JsonObject();
            var reviews = data[account]!.AsObject();
            reviews[key.ToString()] ??= new JsonObject();
            var current = reviews[key.ToString()]!.AsObject();
            foreach (var file in paths)
            {
                if (viewed)
                {
                    var revision = page.Files.FirstOrDefault(candidate => candidate.Path == file);
                    if (revision == null) throw ForgeFailure.Invalid("The requested file is no longer in the diff.");
                    current[file] = revision.Version(page.Head);
                }
                else current.Remove(file);
            }
            if (current.Count == 0) reviews.Remove(key.ToString());
            if (reviews.Count == 0) data.Remove(account);
            await PrivateFile.WriteAsync(path, data.ToJsonString(), cancel);
            marks = data;
        }
        finally { gate.Release(); }
    }

    public void Dispose() => gate.Dispose();
}

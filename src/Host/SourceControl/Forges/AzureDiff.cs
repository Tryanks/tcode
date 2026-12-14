using System.Globalization;
using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;

namespace Tcode.Host.Forges;

internal sealed partial class AzureForge
{
    internal sealed record Iteration(long Id, string Head, string Base);
    internal sealed record Change(string Path, string? Previous, string Kind, string? Object, long? Tracking);
    private sealed record ChangeSet(Iteration Iteration, List<Change> Changes, bool Complete);
    private Task<ChangeSet>? latest;
    private ReviewPage? anchors;

    internal static Change? ReadChange(JsonObject row)
    {
        var item = row["item"];
        if (item.Yes("isFolder") || item.Field("gitObjectType") == "tree" || item.Field("path") is not { } raw) return null;
        var path = raw.TrimStart('/');
        var types = row.Text("changeType").Split(',', StringSplitOptions.TrimEntries);
        string kind = types.Contains("add") ? "create" : types.Contains("delete") ? "delete" : types.Contains("rename") ? "rename" : "modify";
        var previous = (row.Field("originalPath") ?? row.Field("sourceServerItem"))?.TrimStart('/');
        var revision = kind == "delete" ? new string('0', 40) : item.Field("objectId")?.ToLowerInvariant();
        return new(path, kind == "rename" && previous != path ? previous : null, kind, revision, row.CountValue("changeTrackingId"));
    }

    internal static (long Iteration, int Offset) ParseCursor(string cursor)
    {
        if (cursor.Split(':') is not [var first, var second] ||
            !long.TryParse(first, NumberStyles.None, CultureInfo.InvariantCulture, out var id) || id <= 0 ||
            !int.TryParse(second, NumberStyles.None, CultureInfo.InvariantCulture, out var offset))
            throw ForgeFailure.Invalid("Invalid Azure DevOps file page.");
        return (id, offset);
    }

    private async Task<List<Iteration>> IterationsAsync()
    {
        var result = await Get(Versioned($"{Pull}/iterations"));
        var iterations = new List<Iteration>();
        foreach (var row in result["value"].Rows())
            if (row.CountValue("id") is { } id && row["sourceRefCommit"].Field("commitId") is { } head &&
                row["commonRefCommit"].Field("commitId") is { } prior)
                iterations.Add(new(id, head, prior));
        iterations.Sort((a, b) => a.Id.CompareTo(b.Id));
        return iterations;
    }

    private Task<ChangeSet> LatestAsync() => latest ??= ReadChangesAsync(null);

    private async Task<ChangeSet> ReadChangesAsync(long? id)
    {
        var pushes = await IterationsAsync();
        var push = pushes.LastOrDefault(item => id == null || item.Id == id) ?? throw ForgeFailure.Invalid("Unknown Azure DevOps push.");
        var changes = new List<Change>();
        long skip = 0;
        for (int n = 0; n < 10; ++n)
        {
            var page = await Get(Versioned($"{Pull}/iterations/{push.Id}/changes?$top=100&$skip={skip}&$compareTo=0"));
            var rows = page["changeEntries"]?.AsArray() ?? [];
            changes.AddRange(rows.Rows().Select(ReadChange).OfType<Change>());
            if (rows.Count == 0 || page.CountValue("nextSkip") is not { } next || next <= skip) return new(push, changes, true);
            skip = next;
        }
        return new(push, changes, false);
    }

    protected override async Task<JsonObject> LoadTextAsync(string revision, string path)
    {
        var url = $"{Repository}/items?path={Escape("/" + path)}&versionDescriptor.version={revision}&versionDescriptor.versionType=commit&$format=octetStream";
        var result = await Api.SendAsync(HttpMethod.Get, Versioned(url), Cancel, accept: "application/octet-stream", limit: 1024 * 1024);
        return ReviewFile.DecodeText(result.Check(false).Data);
    }

    internal static ReviewFile Diff(Change change, JsonObject? before, JsonObject? after)
    {
        ReviewFile Row(JsonObject patch, long? added = null, long? removed = null) =>
            new(change.Path, change.Previous, change.Kind, added, removed, patch, null, change.Object);
        if (before.Field("type") == "oversized" || after.Field("type") == "oversized") return Row(Wire.Tag("oversized"));
        if (before.Field("type") == "binary" || after.Field("type") == "binary") return Row(Wire.Tag("binary"));
        var (text, additions, deletions) = TextHunks.Build(before.Text("content"), after.Text("content"));
        return Row(text.Length == 0 ? Wire.Tag("hunks", "") : ReviewFile.DecodePatch(text), additions, deletions);
    }

    private async Task<ReviewFile> BuildFileAsync(Iteration push, Change change)
    {
        var old = change.Kind == "create" ? null : await TextAsync(push.Base, change.Previous ?? change.Path);
        var next = change.Kind == "delete" ? null : await TextAsync(push.Head, change.Path);
        Cancel.ThrowIfCancellationRequested();
        return Diff(change, old, next) with
        {
            Url = Key.FileUrl(Kind, change.Kind == "delete" ? push.Base : push.Head, change.Path)
        };
    }

    internal override async Task<ReviewPage> FilesAsync(string? cursor)
    {
        (long Iteration, int Offset)? at = cursor == null ? null : ParseCursor(cursor);
        var source = at == null ? await LatestAsync() : await ReadChangesAsync(at.Value.Iteration);
        int index = at?.Offset ?? 0;
        if (index > source.Changes.Count) throw ForgeFailure.Invalid();
        var files = new List<ReviewFile>();
        long bytes = 0;
        while (index < source.Changes.Count && files.Count < 30 && bytes < 256 * 1024)
        {
            var changes = source.Changes.Skip(index).Take(6);
            var batch = await Task.WhenAll(changes.Select(change => BuildFileAsync(source.Iteration, change)));
            files.AddRange(batch);
            bytes += batch.Sum(file => Encoding.UTF8.GetByteCount(file.Patch.Text("content")));
            index += batch.Length;
        }
        var next = index < source.Changes.Count ? string.Create(CultureInfo.InvariantCulture, $"{source.Iteration.Id}:{index}") : null;
        return new(source.Iteration.Base, source.Iteration.Head, files, next, next == null && source.Complete, source.Changes.Count);
    }

    internal override async Task<ReviewPage> AnchorDiffAsync(IEnumerable<string> paths)
    {
        var source = await LatestAsync();
        var wanted = paths.ToHashSet(StringComparer.Ordinal);
        var files = new List<ReviewFile>();
        foreach (var batch in source.Changes.Where(change => wanted.Contains(change.Path)).Chunk(6))
            files.AddRange(await Task.WhenAll(batch.Select(change => BuildFileAsync(source.Iteration, change))));
        anchors = new(source.Iteration.Base, source.Iteration.Head, files, null, source.Complete, source.Changes.Count);
        return anchors;
    }

    protected override async Task<ReviewPage> ViewedDiffAsync()
    {
        var source = await LatestAsync();
        var files = source.Changes.Where(change => change.Object != null).Select(change =>
            new ReviewFile(change.Path, change.Previous, change.Kind, null, null, Wire.Tag("withheld"), null, change.Object)).ToList();
        return new(source.Iteration.Base, source.Iteration.Head, files, null, source.Complete && files.Count == source.Changes.Count, source.Changes.Count);
    }
}

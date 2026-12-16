using System.Runtime.CompilerServices;
using System.Text;
using System.Text.Json.Nodes;
using Fuju;

namespace Tcode;

internal sealed class DiffDocument
{
    internal sealed record Gap(string Key, int Count, bool Expandable);
    internal readonly record struct Reveal(int Start, int End)
    {
        public Reveal Extend(int direction) => direction switch
        {
            < 0 => this with { End = End + 20 },
            > 0 => this with { Start = Start + 20 },
            _ => new(int.MaxValue, 0)
        };
    }

    internal string Path { get; }
    internal bool Binary { get; }
    internal bool Mismatch { get; }
    internal int Added { get; }
    internal int Removed { get; }
    internal List<(UnifiedDiff.Line? Code, Gap? Hidden)> Parts { get; } = [];
    internal List<UnifiedDiff.Line> Lines { get; } = [];

    public DiffDocument(string path, string patch, string? before, string? after, bool hideWhitespace,
        IReadOnlyDictionary<string, Reveal> revealed)
    {
        Path = path;
        var diff = new UnifiedDiff(patch);
        Binary = diff.Binary;
        var code = diff.Lines.Where(line => line.Old != null || line.New != null).ToList();
        if (code.Count == 0) return;
        Added = code.Count(line => line.Old == null);
        Removed = code.Count(line => line.New == null);
        var oldText = Split(before);
        var newText = Split(after);
        Mismatch = !Matches(code, oldText, true) || !Matches(code, newText, false);
        if (Mismatch) oldText = newText = null;
        if (hideWhitespace) code = UnifiedDiff.WithoutWhitespaceChanges(code);
        int oldLine = 0, newLine = 0;
        var headers = diff.Lines.Where(line => line.Marker == '@').ToDictionary(line => line.Hunk);
        foreach (var section in code.GroupBy(line => line.Hunk))
        {
            var first = section.First();
            int leading = first.Old is int old ? old - oldLine - 1 : (first.New ?? 0) - newLine - 1;
            if (leading > 0) IncludeGap(leading, section.Key);
            else if (headers.TryGetValue(section.Key, out var header)) Parts.Add((header, null));
            foreach (var line in section)
            {
                Add(line);
                oldLine = line.Old ?? oldLine;
                newLine = line.New ?? newLine;
            }
        }
        int trailing = (newText?.Length - newLine) ?? (oldText?.Length - oldLine) ?? 0;
        if (trailing > 0) IncludeGap(trailing, int.MaxValue);

        void Add(UnifiedDiff.Line line)
        {
            Lines.Add(line);
            Parts.Add((line, null));
        }

        void IncludeGap(int count, int hunk)
        {
            string key = $"{path}\0gap:{hunk}";
            bool available = newText != null && count <= newText.Length - newLine ||
                oldText != null && count <= oldText.Length - oldLine;
            var range = available ? revealed.GetValueOrDefault(key) : default;
            int head = Math.Min(range.Start, count), tail = Math.Min(range.End, count - head);
            for (int i = 0; i < head; ++i) Context(i);
            if (head + tail != count) Parts.Add((null, new(key, count - head - tail, available)));
            for (int i = count - tail; i < count; ++i) Context(i);
            oldLine += count;
            newLine += count;

            void Context(int offset)
            {
                string? left = oldText != null && oldLine + offset < oldText.Length ? oldText[oldLine + offset] : null;
                string? right = newText != null && newLine + offset < newText.Length ? newText[newLine + offset] : null;
                Add(new(" " + (right ?? left), ' ', oldLine + offset + 1, newLine + offset + 1, hunk) { OldSource = left });
            }
        }
    }

    private static string[]? Split(string? text)
    {
        if (text == null) return null;
        if (text.Length == 0) return [];
        text = text.Replace("\r\n", "\n");
        return (text.EndsWith('\n') ? text[..^1] : text).Split('\n');
    }

    private static bool Matches(List<UnifiedDiff.Line> code, string[]? text, bool old)
    {
        if (text == null) return true;
        foreach (var line in code)
        {
            if ((old ? line.Old : line.New) is not int number) continue;
            if (number < 1 || number > text.Length || line.Source(old) != text[number - 1]) return false;
        }
        return true;
    }
}

public sealed partial class Workspace
{
    private sealed class DiffPreview
    {
        internal string? Text;
        internal string? Error;
    }

    private readonly ConditionalWeakTable<JsonNode, DiffPreview> previewTexts = new();
    private int pendingPreviewReads;

    private string? DiffPath(string file)
    {
        string cwd = Field(SessionStatus, "cwd");
        if (cwd.Length == 0) cwd = Field(SessionMeta, "cwd");
        return new MarkdownFile(file).Resolve(cwd, MarkdownHome, IsLocalHost);
    }

    private DiffPreview? LoadDiffContext(JsonNode file)
    {
        if (previewTexts.TryGetValue(file, out var cached)) return cached;
        string path = Field(file, "path");
        if (!Online || pendingPreviewReads >= 4 || path.Length == 0 || Field(file, "kind") == "delete" ||
            DiffPath(path) is not { } absolute || FilePatch(file) is not { Length: > 0 } patch ||
            patch.StartsWith("Binary files ", StringComparison.Ordinal) || patch.Contains("GIT binary patch")) return null;
        var preview = new DiffPreview();
        previewTexts.Add(file, preview);
        pendingPreviewReads++;
        _ = Read();
        return preview;

        async Task Read()
        {
            string? text = null, error = null;
            bool invalid = false;
            var result = await Request("query", "read_file_preview", new JsonObject { ["path"] = absolute },
                onError: message => error = message).ConfigureAwait(false);
            if (Field(result, "type") == "file_bytes")
            {
                try { text = new UTF8Encoding(false, true).GetString(Convert.FromBase64String(Field(result, "content"))); }
                catch (Exception ex) when (ex is DecoderFallbackException or FormatException) { invalid = true; }
            }
            window.Post(() =>
            {
                pendingPreviewReads--;
                if (!IsMounted) return;
                preview.Text = text;
                if (invalid) preview.Error = L("diff.context_not_text");
                else if (error != null) preview.Error = L("diff.context_unreadable").Replace("%{reason}", error);
                DiffVersion++;
            });
        }
    }
}

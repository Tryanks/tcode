using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

internal sealed class UnifiedDiff
{
    internal sealed record Line(string Text, char Marker, int? Old, int? New, int Hunk)
    {
        public string? Counterpart { get; set; }
    }
    public List<Line> Lines { get; } = [];

    public UnifiedDiff(string patch)
    {
        int old = 0, next = 0, hunk = 0;
        foreach (var text in patch.Replace("\r\n", "\n").TrimEnd('\n').Split('\n'))
        {
            if (text.StartsWith("@@ -", StringComparison.Ordinal))
            {
                var fields = text.Split(' ', 4);
                if (fields.Length == 4 && Position(fields[1], '-', out old) && Position(fields[2], '+', out next)) hunk++;
                else { old = next = 0; }
                Lines.Add(new(text, '@', null, null, hunk));
                continue;
            }
            var marker = text.Length > 0 ? text[0] : '\0';
            bool code = hunk > 0 && (old > 0 || next > 0);
            int? left = code && marker is '-' or ' ' ? old++ : null;
            int? right = code && marker is '+' or ' ' ? next++ : null;
            Lines.Add(new(text, marker, left, right, hunk));
        }

        static bool Position(string value, char sign, out int number)
        {
            number = 0;
            if (value.Length < 2 || value[0] != sign) return false;
            int comma = value.IndexOf(',');
            return int.TryParse(value.AsSpan(1, (comma >= 0 ? comma : value.Length) - 1), out number) && number >= 0;
        }
    }

    // Align whitespace-only replacements with their original line numbers on both sides.
    // Keep the raw patch for review comments, including the host's line anchors.
    internal static List<Line> WithoutWhitespaceChanges(List<Line> code)
    {
        var result = new List<Line>(code.Count);
        int i = 0;
        while (i < code.Count)
        {
            var line = code[i];
            if (line.Old.HasValue == line.New.HasValue) { result.Add(line); i++; continue; }
            var old = new List<Line>();
            var added = new List<Line>();
            int hunk = line.Hunk;
            while (i < code.Count && code[i].Hunk == hunk && code[i].Old.HasValue != code[i].New.HasValue)
            {
                var item = code[i++];
                (item.Old.HasValue ? old : added).Add(item);
            }
            var positions = new Dictionary<string, Queue<int>>(StringComparer.Ordinal);
            for (int j = 0; j < added.Count; j++)
            {
                string normalized = Normalize(added[j]);
                if (!positions.TryGetValue(normalized, out var matches)) positions.Add(normalized, matches = new());
                matches.Enqueue(j);
            }
            int oldStart = 0, addStart = 0;
            for (int j = 0; j < old.Count; j++)
            {
                if (!positions.TryGetValue(Normalize(old[j]), out var matches)) continue;
                while (matches.TryPeek(out int index) && index < addStart) matches.Dequeue();
                if (!matches.TryDequeue(out int matched)) continue;
                while (oldStart < j) result.Add(old[oldStart++]);
                while (addStart < matched) result.Add(added[addStart++]);
                result.Add(new Line(" " + added[matched].Text[1..], ' ', old[j].Old, added[matched].New, hunk));
                oldStart = j + 1;
                addStart = matched + 1;
            }
            while (oldStart < old.Count) result.Add(old[oldStart++]);
            while (addStart < added.Count) result.Add(added[addStart++]);
        }
        return result;

        static string Normalize(Line line) => string.Concat(line.Text.Skip(1).Where(ch => !char.IsWhiteSpace(ch)));
    }

    public bool Range(bool old, int start, int end, out string excerpt, out int first, out int last)
    {
        excerpt = "";
        first = last = -1;
        if (start < 1 || end < start) return false;
        int expected = start, section = -1;
        var text = new StringBuilder();
        for (int index = 0; index < Lines.Count; index++)
        {
            var line = Lines[index];
            int? number = old ? line.Old : line.New;
            if (first >= 0 && section != line.Hunk) break;
            if (number != expected) continue;
            if (first < 0) { first = index; section = line.Hunk; }
            if (text.Length > 0) text.Append('\n');
            text.Append(line.Text);
            if (expected == end) { last = index; excerpt = text.ToString(); return true; }
            expected++;
        }
        return false;
    }

    public (string Old, string New) SideBySide()
    {
        var left = new StringBuilder();
        var right = new StringBuilder();
        int index = 0;
        while (index < Lines.Count)
        {
            var line = Lines[index];
            if (line.Old != null && line.New == null || line.New != null && line.Old == null)
            {
                var removed = new List<string>();
                var added = new List<string>();
                do
                {
                    if (line.Old is int a) removed.Add($"{a,4} {line.Text}");
                    if (line.New is int b) added.Add($"{b,4} {line.Text}");
                    index++;
                    if (index == Lines.Count) break;
                    line = Lines[index];
                } while (line.Old.HasValue != line.New.HasValue);
                int count = Math.Max(removed.Count, added.Count);
                for (int i = 0; i < count; i++)
                {
                    left.AppendLine(i < removed.Count ? removed[i] : "");
                    right.AppendLine(i < added.Count ? added[i] : "");
                }
            }
            else
            {
                left.AppendLine(line.Old is int a ? $"{a,4} {line.Text}" : line.Text);
                right.AppendLine(line.New is int b ? $"{b,4} {line.Text}" : line.Text);
                index++;
            }
        }
        return (left.ToString(), right.ToString());
    }
}

public sealed partial class Workspace
{
    [State] private partial bool SplitDiff { get; set; }
    [State] private partial bool WrapDiff { get; set; }

    private Node RenderDiff(JsonNode file, string patch, bool local)
    {
        var diff = new UnifiedDiff(patch);
        var tools = Wrap(CheckBox(L("diff.split_view"), () => SplitDiff, v => SplitDiff = v),
            CheckBox(L("diff.toggle_wrap"), () => WrapDiff, v => WrapDiff = v)).Gap(6);
        if (local && !ViewOnly)
            tools.Add(Button(L("diff.add_comment"), () => CommentOnDiff(ToolString(file, "path"), diff)));
        var data = Dynamic(() =>
        {
            if (SplitDiff)
            {
                var (left, right) = diff.SideBySide();
                return Row(Code(left).Grow(), Code(right).Grow()).Gap(4);
            }
            var spans = diff.Lines.Select(line =>
            {
                var span = Span(line.Text + "\n");
                if (line.New != null && line.Old == null) span.Color(FluentColors.SystemFillColorSuccess);
                else if (line.Old != null && line.New == null) span.Color(FluentColors.SystemFillColorCritical);
                return span;
            }).ToArray();
            var text = Text(spans).Font(CodeFont).Selectable();
            return WrapDiff ? text.Wrap() : text;
        });
        return Column(tools, data).Gap(4);

        Node Code(string value)
        {
            var text = Text(value).Font(CodeFont).Selectable();
            return WrapDiff ? text.Wrap() : text;
        }
    }

    private async Task CommentOnDiff(string path, UnifiedDiff diff, bool baseSide = false, int? selectedLine = null, string? sectionId = null, string? sectionTitle = null)
    {
        var session = SessionId;
        var generation = diffRequest;
        bool branch = BranchDiff;
        var old = new Signal<bool>(baseSide);
        var range = TextField(selectedLine?.ToString() ?? "").Header(path).Placeholder("12–14");
        var body = TextArea().Header(L("diff.comment_placeholder")).Height(100);
        var panel = Column(CheckBox(L("pull_requests.conversation.base_side"), () => old.Value, v => old.Value = v), range, body).Gap(4);
        if (!await Form(L("diff.add_comment"), panel, "diff.submit_comment") || ViewOnly || session != SessionId
            || generation != diffRequest || string.IsNullOrWhiteSpace(body.Text)) return;
        var fields = range.Text.Replace('–', '-').Split('-', 2, StringSplitOptions.TrimEntries);
        if (!int.TryParse(fields[0], out int start) || !int.TryParse(fields[^1], out int end) ||
            !diff.Range(old.Value, start, end, out var excerpt, out int first, out int last))
        {
            Error = L("diff.no_text");
            return;
        }
        Command("add_review_comment", new()
        {
            ["session_id"] = session, ["comment"] = new JsonObject
            {
                ["file"] = path, ["line_start"] = start, ["line_end"] = end, ["side"] = old.Value ? "old" : "new",
                ["text"] = body.Text, ["code_excerpt"] = excerpt, ["section_id"] = sectionId ?? (branch ? "branch" : "unstaged"),
                ["section_title"] = sectionTitle ?? (branch ? "Branch changes" : "Working tree"), ["start_index"] = first, ["end_index"] = last,
            },
        });
    }
}

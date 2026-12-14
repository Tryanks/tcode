using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

internal sealed class UnifiedDiff
{
    internal sealed record Line(string Text, char Marker, int? Old, int? New, int Hunk)
    {
        public string? Counterpart { get; set; }
        public string? OldSource { get; init; }
        public string Source(bool old) => old && OldSource != null ? OldSource : Text.Length > 0 ? Text[1..] : "";
    }

    internal sealed record Selection(bool Old, int Start, int End, int First, int Last, string Source, string Excerpt);

    public List<Line> Lines { get; } = [];
    public bool Binary { get; }

    public UnifiedDiff(string patch)
    {
        if (patch.Length == 0) return;
        var lines = patch.Replace("\r\n", "\n").Split('\n');
        int count = lines.Length - (lines[^1].Length == 0 ? 1 : 0);
        bool standard = lines.Any(line => Header(line, out _, out _));
        Binary = lines.Any(line => line.StartsWith("Binary files ", StringComparison.Ordinal) || line == "GIT binary patch");
        if (!standard && (Binary || lines.Any(line => line.StartsWith("diff --git ", StringComparison.Ordinal)))) return;
        int old = 1, next = 1, hunk = standard ? 0 : 1;
        for (int index = 0; index < count; ++index)
        {
            string text = lines[index];
            if (Header(text, out int previous, out int current))
            {
                old = previous;
                next = current;
                Lines.Add(new(text, '@', null, null, ++hunk));
                continue;
            }
            if (hunk == 0 || text == @"\ No newline at end of file" || standard && text.StartsWith('\\')) continue;
            if (text.StartsWith('-')) Lines.Add(new(text, '-', old++, null, hunk));
            else if (text.StartsWith('+')) Lines.Add(new(text, '+', null, next++, hunk));
            else Lines.Add(new(standard && text.StartsWith(' ') ? text : " " + text, ' ', old++, next++, hunk));
        }

        static bool Header(string line, out int left, out int right)
        {
            left = right = 0;
            if (!line.StartsWith("@@ -", StringComparison.Ordinal)) return false;
            var fields = line.Split(' ', 4, StringSplitOptions.RemoveEmptyEntries);
            return fields.Length == 4 && fields[3].StartsWith("@@", StringComparison.Ordinal) &&
                Position(fields[1], '-', out left) && Position(fields[2], '+', out right);
        }

        static bool Position(string value, char sign, out int number)
        {
            number = 0;
            if (value.Length < 2 || value[0] != sign) return false;
            int comma = value.IndexOf(',');
            return int.TryParse(value.AsSpan(1, (comma >= 0 ? comma : value.Length) - 1), out number) && number >= 0;
        }
    }

    internal static Selection? Select(IReadOnlyList<Line> rows, bool old, int anchor, int active)
    {
        int start = Math.Min(anchor, active), end = Math.Max(anchor, active);
        if (start < 1 || end - start >= rows.Count) return null;
        int first = -1, last = -1, expected = start;
        var source = new StringBuilder();
        for (int index = 0; index < rows.Count; ++index)
        {
            var line = rows[index];
            if ((old ? line.Old : line.New) != expected) continue;
            if (first < 0) first = index;
            else source.Append('\n');
            source.Append(line.Source(old));
            if (expected == end) { last = index; break; }
            expected++;
        }
        if (last < 0) return null;
        int? oldStart = null, newStart = null;
        int left = 0, right = 0;
        var excerpt = new StringBuilder();
        for (int index = first; index <= last; ++index)
        {
            var line = rows[index];
            if (line.Old == null && line.New == null) continue;
            oldStart ??= line.Old;
            newStart ??= line.New;
            if (line.Old != null) left++;
            if (line.New != null) right++;
            excerpt.Append('\n').Append(line.Marker).Append(line.Source(old));
        }
        return new(old, start, end, first, last, source.ToString(),
            $"@@ -{oldStart ?? 0},{left} +{newStart ?? 0},{right} @@{excerpt}");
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
                result.Add(new Line(" " + added[matched].Source(false), ' ', old[j].Old, added[matched].New, hunk)
                    { OldSource = old[j].Source(true) });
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

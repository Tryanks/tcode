using System.Globalization;
using System.Text;

namespace Tcode.Host;

internal static class TextHunks
{
    private const int Context = 3;
    private readonly record struct Region(int OldStart, int OldEnd, int NewStart, int NewEnd);
    private readonly record struct Common(int Old, int New, int Length);

    private static List<string> Lines(string source, bool includeNewlines)
    {
        var rows = new List<string>();
        for (int start = 0; start < source.Length;)
        {
            int end = source.IndexOf('\n', start);
            if (end == -1)
            {
                rows.Add(source[start..]);
                break;
            }
            int limit = includeNewlines ? end + 1 : end > start && source[end - 1] == '\r' ? end - 1 : end;
            rows.Add(start == end ? includeNewlines ? "\n" : "" : source[start..limit]);
            start = end + 1;
        }
        return rows;
    }

    private static Common FindCommon(List<string> old, List<string> next, Region area, ref long budget)
    {
        const int maxRepetition = 64;
        var occurrences = new Dictionary<string, List<int>>(StringComparer.Ordinal);
        for (int i = area.OldStart; i < area.OldEnd; ++i)
        {
            if (!occurrences.TryGetValue(old[i], out var ids)) occurrences.Add(old[i], ids = []);
            if (ids.Count <= maxRepetition) ids.Add(i);
        }
        Common best = default;
        int rarity = maxRepetition + 1;
        for (int j = area.NewStart; j < area.NewEnd && budget > 0; ++j)
        {
            if (!occurrences.TryGetValue(next[j], out var ids) || ids.Count > maxRepetition) continue;
            int skip = j;
            foreach (var i in ids)
            {
                if (--budget <= 0) break;
                int left = i, right = i + 1;
                int n = j, end = j + 1;
                int count = ids.Count;
                while (left > area.OldStart && n > area.NewStart && --budget > 0 && old[left - 1] == next[n - 1])
                {
                    left--;
                    n--;
                    count = Math.Min(count, occurrences[old[left]].Count);
                }
                while (right < area.OldEnd && end < area.NewEnd && --budget > 0 && old[right] == next[end])
                {
                    count = Math.Min(count, occurrences[old[right]].Count);
                    right++;
                    end++;
                }
                if (count < rarity || count == rarity && right - left > best.Length)
                {
                    best = new(left, n, right - left);
                    rarity = count;
                }
                skip = Math.Max(skip, end - 1);
            }
            j = skip;
        }
        return best;
    }

    private static List<Region> Changes(List<string> old, List<string> next)
    {
        var pending = new Stack<Region>();
        pending.Push(new(0, old.Count, 0, next.Count));
        var changes = new List<Region>();
        long budget = 64L * (old.Count + next.Count);
        while (pending.TryPop(out var area))
        {
            int left = area.OldStart, right = area.OldEnd, start = area.NewStart, end = area.NewEnd;
            while (left < right && start < end && old[left] == next[start]) { left++; start++; }
            while (left < right && start < end && old[right - 1] == next[end - 1]) { right--; end--; }
            if (left == right && start == end) continue;
            var rest = new Region(left, right, start, end);
            budget -= right - left + end - start;
            if (left < right && start < end && budget > 0 && FindCommon(old, next, rest, ref budget) is { Length: > 0 } match)
            {
                pending.Push(new(match.Old + match.Length, right, match.New + match.Length, end));
                pending.Push(new(left, match.Old, start, match.New));
            }
            else changes.Add(rest);
        }
        return changes;
    }

    internal static (string Text, int Additions, int Deletions) Build(string before, string after,
        long oldStart = 1, long newStart = 1, bool includeNewlines = true, bool omitUnitCount = true)
    {
        if (before == after) return ("", 0, 0);
        var old = Lines(before, includeNewlines);
        var next = Lines(after, includeNewlines);
        var changes = Changes(old, next);
        var output = new StringBuilder();
        void Line(char sign, string value)
        {
            output.Append(sign).Append(value);
            if (!includeNewlines) output.Append('\n');
            else if (!value.EndsWith('\n')) output.Append("\n\\ No newline at end of file\n");
        }
        string Range(long origin, int start, int end)
        {
            if (end == start) return string.Create(CultureInfo.InvariantCulture, $"{start},0");
            long first = Math.Max(1, origin) + start;
            return omitUnitCount && end == start + 1 ? first.ToString(CultureInfo.InvariantCulture) :
                string.Create(CultureInfo.InvariantCulture, $"{first},{end - start}");
        }

        int added = 0, deleted = 0;
        for (int i = 0; i < changes.Count;)
        {
            int last = i;
            while (last + 1 < changes.Count && changes[last + 1].OldStart - changes[last].OldEnd <= 2 * Context) last++;
            int begin = Math.Max(0, changes[i].OldStart - Context);
            int end = Math.Min(old.Count, changes[last].OldEnd + Context);
            int beginNew = changes[i].NewStart - (changes[i].OldStart - begin);
            int endNew = changes[last].NewEnd + (end - changes[last].OldEnd);
            output.Append("@@ -").Append(Range(oldStart, begin, end)).Append(" +").Append(Range(newStart, beginNew, endNew)).Append(" @@\n");
            int cursor = begin;
            for (; i <= last; ++i)
            {
                var change = changes[i];
                while (cursor < change.OldStart) Line(' ', old[cursor++]);
                while (cursor < change.OldEnd) Line('-', old[cursor++]);
                for (int j = change.NewStart; j < change.NewEnd; ++j) Line('+', next[j]);
                deleted += change.OldEnd - change.OldStart;
                added += change.NewEnd - change.NewStart;
            }
            while (cursor < end) Line(' ', old[cursor++]);
        }
        return (output.ToString(), added, deleted);
    }
}

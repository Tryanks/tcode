using System.Text;
using System.Text.RegularExpressions;

namespace Tcode;

internal static partial class DiffWords
{
    internal readonly record struct Segment(int Start, int End);
    internal sealed record Changes(List<Segment> Removed, List<Segment> Added);

    [GeneratedRegex(@"[\p{L}\p{M}\p{N}_]+(?:[.'’:\u00B7][\p{L}\p{M}\p{N}_]+)*|\s+|\S", RegexOptions.CultureInvariant)]
    private static partial Regex Words();

    internal static Changes Compare(string old, string next)
    {
        var result = new Changes([], []);
        if (Encoding.UTF8.GetByteCount(old) > 1000 || Encoding.UTF8.GetByteCount(next) > 1000) return result;
        var a = Words().Matches(old).ToArray();
        var b = Words().Matches(next).ToArray();
        // Bound the alignment table to the same 1,000-byte replacement lines as the original UI.
        var matches = new ushort[a.Length + 1, b.Length + 1];
        for (int i = a.Length - 1; i >= 0; i--)
            for (int j = b.Length - 1; j >= 0; j--)
                matches[i, j] = a[i].ValueSpan.SequenceEqual(b[j].ValueSpan)
                    ? (ushort)(1 + matches[i + 1, j + 1]) : Math.Max(matches[i + 1, j], matches[i, j + 1]);
        if (8 * matches[0, 0] < a.Length + b.Length) return result;
        int left = 0, right = 0;
        while (left < a.Length || right < b.Length)
        {
            if (left < a.Length && right < b.Length && a[left].ValueSpan.SequenceEqual(b[right].ValueSpan))
            {
                left++;
                right++;
            }
            else if (right >= b.Length || left < a.Length && matches[left + 1, right] >= matches[left, right + 1])
                Add(old, result.Removed, a[left++]);
            else Add(next, result.Added, b[right++]);
        }
        return result;
    }

    private static void Add(string source, List<Segment> ranges, Match word)
    {
        int end = word.Index + word.Length;
        if (ranges.Count > 0 && source.AsSpan(ranges[^1].End, word.Index - ranges[^1].End).IsWhiteSpace())
            ranges[^1] = new(ranges[^1].Start, end);
        else ranges.Add(new(word.Index, end));
    }
}

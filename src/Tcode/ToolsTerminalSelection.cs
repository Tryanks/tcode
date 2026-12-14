using System.Text;

namespace Tcode;

public sealed partial class Workspace
{
    internal sealed partial class TerminalScreen
    {
        internal readonly record struct Position(long Line, int Column, bool After = false)
        {
            public bool Before(Position other) => (Line, Column, After).CompareTo((other.Line, other.Column, other.After)) < 0;
        }

        private readonly record struct Span(Position First, Position Last)
        {
            public bool Contains(long line, int column) =>
                (line > First.Line || line == First.Line && column >= First.Column) &&
                (line < Last.Line || line == Last.Line && column <= Last.Column);
        }

        private readonly record struct Mark(Position Start, Position End, int Clicks);
        private Mark? selection;
        private Span? marked;
        public bool HasSelection => marked.HasValue;
        private const string Delimiters = " \t,│`|:\"'()[]{}<>";
        private static readonly string[] Schemes =
        [
            "http://", "https://", "ipfs:", "ipns:", "magnet:", "mailto:", "gemini://", "gopher://", "news:",
            "file://", "git://", "ssh:", "ftp://", "zed://"
        ];

        public void ClearSelection()
        {
            marked = null;
            selection = null;
        }

        public void SelectAll()
        {
            if (Columns == 0 || Rows == 0) return;
            MarkSelection(new(new(Evicted, 0), new(Last, Columns - 1), 3));
        }

        public Position Point(int row, int column, bool right)
        {
            long line = Top + Math.Clamp(row, 0, Math.Max(0, Rows - 1));
            int x = Math.Clamp(column, 0, Math.Max(0, Columns - 1));
            if (x > 0 && At(line).At(x).Width == 0) return new(line, x - 1, true);
            return new(line, x, right && At(line).At(x).Width != 2);
        }

        public void Start(Position point, int clicks, bool extend)
        {
            if (extend && selection != null) Update(point);
            else MarkSelection(new(point, point, clicks));
        }

        public void Update(Position point)
        {
            if (selection is { } old) MarkSelection(old with { End = point });
        }

        private void MarkSelection(Mark current)
        {
            selection = current;
            marked = null;
            if (Columns == 0 || Rows == 0) return;
            var first = current.Start;
            var last = current.End;
            if (last.Before(first)) (first, last) = (last, first);
            if (current.Clicks >= 3)
            {
                first = new(first.Line, 0);
                last = new(last.Line, Columns - 1);
            }
            else if (current.Clicks == 2)
            {
                static bool IsWord(Glyph cell) => cell.Width == 0 ||
                    cell.Text is { Length: > 0 } text && !Delimiters.Contains(text[0]);
                var start = At(first.Line);
                var end = At(last.Line);
                while (first.Column > 0 && IsWord(start.At(first.Column - 1))) first = new(first.Line, first.Column - 1);
                while (last.Column + 1 < Columns && IsWord(end.At(last.Column + 1))) last = new(last.Line, last.Column + 1);
            }
            else
            {
                if (first == last) return;
                if (first.After)
                {
                    int next = first.Column + Math.Max(1, At(first.Line).At(first.Column).Width);
                    first = next >= Columns ? new(first.Line + 1, 0) : new(first.Line, next);
                }
                if (!last.After) last = last.Column > 0 ? new(last.Line, last.Column - 1) : new(last.Line - 1, Columns - 1);
            }
            if (last.Line < Evicted || first.Line > Last || last.Before(first)) return;
            marked = new(first, last);
        }

        public (int Start, int End, string Text)? SelectedText()
        {
            if (marked is not { } range) return null;
            var output = new StringBuilder();
            long first = Math.Max(range.First.Line, Evicted), last = Math.Min(range.Last.Line, Last);
            for (long n = first; n <= last; n++)
            {
                var row = At(n);
                int left = n == range.First.Line ? range.First.Column : 0;
                int right = Math.Min(row.Cells.Length - 1, n == range.Last.Line ? range.Last.Column : Columns - 1);
                int lineStart = output.Length;
                for (int i = left; i <= right; i++)
                {
                    var cell = row.Cells[i];
                    if (cell.Width != 0) output.Append(cell.Text is { Length: > 0 } value ? value : " ");
                }
                while (output.Length > lineStart && char.IsWhiteSpace(output[^1])) output.Length--;
                if (n < last && !row.Wrapped) output.Append('\n');
            }
            string text = output.ToString().Trim('\n');
            return text.Length == 0 ? null : ((int)(first - Evicted + 1), (int)(last - Evicted + 1), text);
        }

        private static Uri? Link(string? value)
        {
            if (string.IsNullOrEmpty(value) || !Schemes.Any(s => value.StartsWith(s, StringComparison.OrdinalIgnoreCase))) return null;
            return Uri.TryCreate(value, UriKind.Absolute, out var uri) ? uri : null;
        }

        public Uri? LinkAt(Position point)
        {
            var direct = At(point.Line).At(point.Column).Link;
            if (direct != null) return Link(direct);
            long first = point.Line;
            while (first > Top && At(first - 1).Wrapped) first--;
            var word = new StringBuilder();
            int cursor = -1;
            for (long line = first; line < Top + Rows; line++)
            {
                var row = At(line);
                for (int col = 0; col < Columns; col++)
                {
                    var cell = row.At(col);
                    if (cell.Width == 0) continue;
                    string value = cell.Text ?? " ";
                    if (value.Length == 0 || char.IsControl(value[0]) || char.IsWhiteSpace(value[0]) ||
                        "<>\"{|}^⟨⟩`'".Contains(value[0]))
                    {
                        if (cursor != -1) return Scan(word, cursor);
                        word.Clear();
                        continue;
                    }
                    if (line == point.Line && col == point.Column) cursor = word.Length;
                    word.Append(value);
                }
                if (!row.Wrapped) break;
            }
            return Scan(word, cursor);

            static Uri? Scan(StringBuilder word, int cursor)
            {
                if (cursor < 0) return null;
                string text = word.ToString().TrimEnd('.', ',', ':', ';', '!', '?');
                if (cursor >= text.Length) return null;
                int index = text.Length;
                foreach (var scheme in Schemes)
                {
                    int start = text.IndexOf(scheme, StringComparison.OrdinalIgnoreCase);
                    if (start >= 0 && start <= cursor) index = Math.Min(start, index);
                }
                return index == text.Length ? null : Link(text[index..]);
            }
        }
    }
}

using System.Runtime.CompilerServices;
using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly ConditionalWeakTable<JsonNode, FileColors> diffColors = new();

    // A patch can span thousands of virtualized rows. Highlight whole file sides once
    // and only construct styled spans for rows currently mounted in the viewport.
    private sealed class FileColors(JsonNode file)
    {
        private sealed record Run(int End, uint? Color, bool Italic, int? Weight);
        private sealed class Side
        {
            public readonly Dictionary<int, int> Offsets = [];
            public readonly Signal<Run[]> Runs = new([]);
        }
        private readonly Dictionary<(bool, bool), Side> sides = [];

        internal Node Line(string name, UnifiedDiff.Line line, bool old, bool wrap, bool invisibles, CancellationToken cancel)
        {
            string value = line.Text.Length > 0 ? line.Text[1..] : "";
            string Display(string text) => invisibles ? text.Replace(" ", "·").Replace("\t", "→   ") : text;
            var window = AppWindow.Current;
            return Dynamic(() =>
            {
                bool dark = window.Theme.IsDark;
                if (!sides.TryGetValue((old, dark), out var side))
                {
                    sides[(old, dark)] = side = new();
                    var language = Path.GetExtension(name).TrimStart('.');
                    if (language.Length > 0) _ = Highlight(side, language, old, dark, window, cancel);
                }
                var runs = side.Runs.Value;
                var spans = new List<TextSpan>();
                if ((old ? line.Old : line.New) is int number && side.Offsets.TryGetValue(number, out int start) && runs.Length > 0)
                {
                    int end = start + value.Length;
                    int index = Array.BinarySearch(runs, new Run(start + 1, null, false, null), RunOrder);
                    if (index < 0) index = ~index;
                    for (int pos = start; pos < end && index < runs.Length; index++)
                    {
                        var run = runs[index];
                        int next = Math.Min(run.End, end);
                        var span = Span(Display(value[(pos - start)..(next - start)])).Font(Design.Mono);
                        if (run.Color is uint color) span.Color(Color.Hex(color));
                        if (run.Italic) span.Italic();
                        if (run.Weight is int weight) span.FontWeight(weight);
                        spans.Add(span);
                        pos = next;
                    }
                }
                var text = (spans.Count > 0 ? Text(spans.ToArray()) : Text(Display(value))).Font(Design.Mono)
                    .FontSize(13).Color(Design.Ink).Selectable().Padding(8, 0).Grow();
                return wrap ? text.Wrap() : text;
            }).Grow();
        }

        private static readonly IComparer<Run> RunOrder = Comparer<Run>.Create((a, b) => a.End.CompareTo(b.End));

        private async Task Highlight(Side side, string language, bool old, bool dark, AppWindow window, CancellationToken cancel)
        {
            var source = new StringBuilder();
            var patch = (string?)file["diff"] ?? "";
            if (patch.Length > 512 * 1024) return;
            foreach (var line in new UnifiedDiff(patch).Lines)
            {
                if ((old ? line.Old : line.New) is not int number) continue;
                side.Offsets[number] = source.Length;
                source.Append(line.Text.AsSpan(1)).Append('\n');
                if (source.Length > 256 * 1024) return;
            }
            if (source.Length == 0) return;
            try
            {
                var result = await Connection.RenderMarkup("highlight", new()
                {
                    ["source"] = source.ToString(), ["language"] = language, ["dark"] = dark
                }, cancel).ConfigureAwait(false);
                if (result is not JsonArray tokens) return;
                var runs = tokens.OfType<JsonArray>().Where(t => t.Count == 4)
                    .Select(t => new Run((int)t[0]!, (uint?)t[1], (bool?)t[2] == true, (int?)t[3])).ToArray();
                window.Post(() => { if (!cancel.IsCancellationRequested) side.Runs.Value = runs; });
            }
            catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
            catch (IOException) { } // The patch remains readable when the native highlighter is unavailable.
        }
    }
}

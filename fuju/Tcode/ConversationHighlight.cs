using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class HighlightedCode(string source, string language) : Component
    {
        private readonly Signal<JsonNode?> runs = new(null);
        private int request;

        protected override Node Build()
        {
            var window = AppWindow.Current;
            if (language.Length != 0 && source.Length != 0 && Encoding.UTF8.GetByteCount(source) <= 256 * 1024)
                Effect.Start(() =>
                {
                    bool dark = window.Theme.IsDark;
                    _ = Highlight(window, dark, ++request, Unmounted);
                });
            return Dynamic(() =>
            {
                if (runs.Value is not JsonArray { Count: > 0 } tokens)
                    return Text(source).Font(CodeFont).Wrap().Selectable();
                var spans = new List<TextSpan>(tokens.Count);
                int start = 0;
                foreach (var item in tokens)
                {
                    if (item is not JsonArray { Count: 4 } token || (int?)token[0] is not { } end ||
                        end <= start || end > source.Length) return Text(source).Font(CodeFont).Wrap().Selectable();
                    var span = Span(source[start..end]).Font(CodeFont);
                    if ((uint?)token[1] is { } rgb) span.Color(Color.Hex(rgb));
                    if ((bool?)token[2] == true) span.Italic();
                    if ((int?)token[3] is { } weight) span.FontWeight(weight);
                    spans.Add(span);
                    start = end;
                }
                if (start < source.Length) spans.Add(Span(source[start..]).Font(CodeFont));
                return Text(spans.ToArray()).Wrap().Selectable();
            });
        }

        private async Task Highlight(AppWindow window, bool dark, int generation, CancellationToken cancel)
        {
            JsonNode? result;
            try
            {
                result = await Connection.RenderMarkup("highlight", new JsonObject
                    { ["source"] = source, ["language"] = language, ["dark"] = dark }, cancel).ConfigureAwait(false);
            }
            catch (OperationCanceledException) when (cancel.IsCancellationRequested) { return; }
            catch (Exception) { result = null; }
            window.Post(() => { if (!cancel.IsCancellationRequested && generation == request) runs.Value = result; });
        }
    }
}

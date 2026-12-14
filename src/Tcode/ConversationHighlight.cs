using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class HighlightedCode(string source, string language) : Component
    {
        private readonly Signal<SyntaxHighlighting.Run[]> runs = new([]);
        private int request;

        protected override Node Build()
        {
            var window = AppWindow.Current;
            if (language.Length != 0 && source.Length != 0)
                Effect.Start(() =>
                {
                    bool dark = window.Theme.IsDark;
                    _ = Highlight(window, dark, ++request, Unmounted);
                });
            return Dynamic(() =>
            {
                if (runs.Value is not { Length: > 0 } tokens)
                    return Text(source).Font(CodeFont).Selectable();
                var spans = new List<TextSpan>(tokens.Length);
                int start = 0;
                foreach (var token in tokens)
                {
                    var span = Span(source[start..token.End]).Font(CodeFont);
                    if (token.Color is { } rgb) span.Color(Color.Hex(rgb));
                    if (token.Italic) span.Italic();
                    if (token.Weight is { } weight) span.FontWeight(weight);
                    spans.Add(span);
                    start = token.End;
                }
                if (start < source.Length) spans.Add(Span(source[start..]).Font(CodeFont));
                return Text(spans.ToArray()).Selectable();
            });
        }

        private async Task Highlight(AppWindow window, bool dark, int generation, CancellationToken cancel)
        {
            try
            {
                var result = await SyntaxHighlighting.Highlight(source, language, dark, cancel).ConfigureAwait(false);
                window.Post(() => { if (!cancel.IsCancellationRequested && generation == request) runs.Value = result; });
            }
            catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
        }
    }
}

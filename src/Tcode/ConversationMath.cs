using System.Text.Json.Nodes;
using Fuju;
using Fuju.Imaging;
using Markdig;
using Markdig.Helpers;
using Markdig.Parsers;
using Markdig.Syntax.Inlines;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class MathNotation(string source, bool display) : LeafInline
    {
        internal string Source { get; } = source;
        internal bool Display { get; } = display;
    }

    // Markdig provides dollar-delimited math. Tcode also accepts LaTeX's explicit delimiters.
    private sealed class MathDelimiters : InlineParser
    {
        internal MathDelimiters() => OpeningCharacters = ['\\'];

        public override bool Match(InlineProcessor processor, ref StringSlice slice)
        {
            int start = slice.Start;
            if (start + 1 >= slice.End || slice.Text[start + 1] is not ('(' or '[')) return false;
            bool display = slice.Text[start + 1] == '[';
            char close = display ? ']' : ')';
            for (int end = start + 2; end < slice.End && end - start <= 8194; end++)
            {
                if (slice.Text[end] is '\n' or '\r') return false;
                if (slice.Text[end] != '\\' || slice.Text[end + 1] != close) continue;
                var source = slice.Text[(start + 2)..end];
                if (string.IsNullOrWhiteSpace(source)) return false;
                processor.Inline = new MathNotation(source, display);
                slice.Start = end + 2;
                return true;
            }
            return false;
        }
    }

    private static MarkdownPipeline ConversationParser()
    {
        var parser = new MarkdownPipelineBuilder().UsePipeTables().UseEmphasisExtras().UseAutoLinks().UseMathematics();
        parser.InlineParsers.Insert(0, new MathDelimiters());
        return parser.Build();
    }

    private sealed class Formula(string source, bool display, Locale language) : Component
    {
        private readonly Signal<bool> showingSource = new(false);
        private readonly Signal<JsonNode?> diagram = new(null);
        private readonly Signal<string> failure = new("");
        private int generation;
        internal InlineObjectSpan? Span { get; set; }

        protected override Node Build()
        {
            var app = AppWindow.Current;
            var cancel = Unmounted;
            Effect.Start(() => { _ = Draw(app, app.Theme.IsDark, ++generation, cancel); });
            var face = Dynamic(() =>
            {
                if (showingSource.Value || failure.Value.Length != 0 || diagram.Value is not { } result)
                    return Text(source).Font(CodeFont).Wrap().Selectable();
                var width = (float?)result["width"] ?? 0;
                var height = (float?)result["height"] ?? 0;
                float factor = Math.Min(1, Math.Max(80, app.Size.Width - 65) / Math.Max(1, width));
                Span?.BaselineOffset((((float?)result["baseline"] ?? height) - height) * factor);
                return Image(SvgSource.FromText((string)result["svg"]!)).Width(Math.Max(1, width * factor))
                    .Height(Math.Max(1, height * factor)).AccessibleName(source);
            }).ContextMenu(
                MenuFlyoutItem(language.Get("markdown.math_copy"), () => { if (app.Clipboard != null) _ = app.Clipboard.SetTextAsync(source); }),
                MenuFlyoutItem(language.Get("markdown.math_show_source"), () => showingSource.Value = true),
                MenuFlyoutItem(language.Get("markdown.math_show_rendered"), () => showingSource.Value = false));
            if (Span != null) return face.ToolTip(source);
            return Column(face.AlignSelf(Align.Start), Dynamic(() =>
                SubtleButton(language.Get(showingSource.Value ? "markdown.math_show_rendered" : "markdown.math_show_source"),
                    () => showingSource.Value = !showingSource.Value).FontSize(11).AlignSelf(Align.Start)),
                Show(() => failure.Value.Length != 0, () => Text(() => failure.Value).Wrap())).Gap(3).AlignItems(Align.Stretch);
        }

        private async Task Draw(AppWindow app, bool dark, int request, CancellationToken cancel)
        {
            try
            {
                var result = await Connection.RenderMarkup("math",
                    new() { ["source"] = source, ["display"] = display, ["dark"] = dark }, cancel).ConfigureAwait(false);
                if (result?["svg"] == null) throw new IOException("No rendered formula.");
                app.Post(() =>
                {
                    if (cancel.IsCancellationRequested || generation != request) return;
                    failure.Value = "";
                    diagram.Value = result;
                });
            }
            catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
            catch (Exception error)
            {
                app.Post(() =>
                {
                    if (!cancel.IsCancellationRequested && generation == request) failure.Value =
                        language.Get("markdown.math_error").Replace("%{error}", error.Message);
                });
            }
        }
    }

    private static InlineObjectSpan InlineFormula(string source, bool display, Workspace? owner)
    {
        var formula = new Formula(source, display, owner?.locale ?? new Locale());
        return formula.Span = InlineObject(formula, source);
    }
}

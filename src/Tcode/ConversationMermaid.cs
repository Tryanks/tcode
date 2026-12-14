using Fuju;
using Fuju.Imaging;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    internal sealed class MermaidPreview
    {
        internal readonly Signal<bool> ShowSource = new(false);
        private (string Source, bool Dark, MermaidDrawing Drawing)? last;
        internal void Remember(string source, bool dark, MermaidDrawing diagram) => last = (source, dark, diagram);
        internal MermaidDrawing? Previous(string source, bool dark) =>
            last is { } saved && saved.Dark == dark && source.StartsWith(saved.Source.TrimEnd(), StringComparison.Ordinal)
                ? saved.Drawing : null;
    }

    private sealed class MermaidFence(string source, Locale language, Workspace? owner,
        MermaidPreview? previous = null, Func<bool>? streaming = null) : Component
    {
        private readonly MermaidPreview preview = previous ?? new();
        private readonly Signal<MermaidDrawing?> diagram = new(null);
        private readonly Signal<string> error = new("");
        private int generation;

        protected override Node Build()
        {
            var app = AppWindow.Current;
            Effect.Start(() =>
            {
                bool dark = app.Theme.IsDark;
                diagram.Value = preview.Previous(source, dark);
                error.Value = "";
                _ = Render(app, dark, ++generation, Unmounted);
            });
            bool Failed() => error.Value.Length != 0 && streaming?.Invoke() != true;
            return Column(Dynamic(() =>
            {
                if (preview.ShowSource.Value || Failed())
                    return Column(Text(source).Font(CodeFont).Wrap().Selectable(),
                        Show(Failed, () => Text(() => error.Value).Wrap()));
                if (diagram.Value is not { } result) return Text(language.Get("markdown.mermaid_drawing"));
                float scale = Math.Min(1, Math.Min(Math.Max(160, app.Size.Width - 48) / result.Width, 600 / result.Height));
                var graphicSource = SvgSource.FromText(result.Svg);
                string title = language.Get("markdown.mermaid_diagram");
                var graphic = Image(graphicSource).MaxWidth(result.Width * scale).Height(Math.Max(1, result.Height * scale))
                    .AccessibleName(title);
                return owner == null ? graphic : graphic.Focusable().Clickable(() => owner.OpenImage(title, graphicSource));
            }), Row(Dynamic(() =>
                SubtleButton(language.Get(preview.ShowSource.Value ? "markdown.mermaid_show_diagram" : "markdown.mermaid_show_source"),
                    () => preview.ShowSource.Value = !preview.ShowSource.Value).FontSize(12).Visible(() => !Failed())),
                SubtleButton(language.Get("markdown.code_copy"), () =>
                {
                    if (app.Clipboard != null) _ = app.Clipboard.SetTextAsync(source);
                }).FontSize(12)).AlignItems(Align.Center)).Gap(3).AlignItems(Align.Stretch);
        }

        private async Task Render(AppWindow app, bool dark, int request, CancellationToken cancel)
        {
            try
            {
                var result = await Task.Run(() => MermaidDrawing.Render(source, dark), cancel).ConfigureAwait(false);
                app.Post(() =>
                {
                    if (cancel.IsCancellationRequested || request != generation) return;
                    preview.Remember(source, dark, result);
                    diagram.Value = result;
                });
            }
            catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
            catch (Exception failure)
            {
                app.Post(() =>
                {
                    if (!cancel.IsCancellationRequested && request == generation) error.Value =
                        language.Get("markdown.mermaid_error_detail").Replace("%{message}", failure.Message);
                });
            }
        }
    }
}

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

        protected override Node Build()
        {
            var app = AppWindow.Current;
            var render = Resource.Create(() => app.Theme.IsDark,
                (dark, cancel) => Task.Run(() => (Dark: dark, Drawing: MermaidDrawing.Render(source, dark)), cancel));
            Effect.Start(() =>
            {
                if (render.HasValue && render.Value.Dark == app.Theme.IsDark)
                    preview.Remember(source, render.Value.Dark, render.Value.Drawing);
            });

            bool Failed() => render.Error != null && streaming?.Invoke() != true;
            Node Source(Exception? error)
            {
                var label = Text(source).Font(CodeFont).Wrap().Selectable();
                return error == null ? label : Column(label,
                    Text(language.Get("markdown.mermaid_error_detail").Replace("%{message}", error.Message)).Wrap());
            }

            return Column(Dynamic(() =>
            {
                if (preview.ShowSource.Value || Failed()) return Source(Failed() ? render.Error : null);
                var dark = app.Theme.IsDark;
                var result = render.HasValue && render.Value.Dark == dark
                    ? render.Value.Drawing : preview.Previous(source, dark);
                if (result == null) return Text(language.Get("markdown.mermaid_drawing"));
                float scale = Math.Min(1, Math.Min(Math.Max(160, app.Size.Width - 48) / result.Width, 600 / result.Height));
                var graphicSource = SvgSource.FromText(result.Svg);
                string title = language.Get("markdown.mermaid_diagram");
                var graphic = Image(graphicSource).ErrorContent(Source).MaxWidth(result.Width * scale)
                    .Height(Math.Max(1, result.Height * scale)).AccessibleName(title);
                return owner == null ? graphic : graphic.Focusable().Clickable(() => owner.OpenImage(title, graphicSource));
            }), Row(Dynamic(() =>
                SubtleButton(language.Get(preview.ShowSource.Value ? "markdown.mermaid_show_diagram" : "markdown.mermaid_show_source"),
                    () => preview.ShowSource.Value = !preview.ShowSource.Value).FontSize(12).Visible(() => !Failed())),
                SubtleButton(language.Get("markdown.code_copy"), () =>
                {
                    if (app.Clipboard != null) _ = app.Clipboard.SetTextAsync(source);
                }).FontSize(12)).AlignItems(Align.Center)).Gap(3).AlignItems(Align.Stretch);
        }
    }
}

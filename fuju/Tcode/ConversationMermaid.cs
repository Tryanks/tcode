#if !TCODE_BROWSER
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Imaging;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class MermaidFence(string source, Locale language) : Component
    {
        private readonly Signal<bool> showSource = new(false);
        private readonly Signal<JsonNode?> diagram = new(null);
        private readonly Signal<string> error = new("");

        protected override Node Build()
        {
            var app = AppWindow.Current;
            _ = Render(app, Unmounted);
            return Column(Dynamic(() =>
            {
                if (showSource.Value || error.Value.Length != 0)
                    return Column(Text(source).Font(CodeFont).Wrap().Selectable(),
                        Show(() => error.Value.Length != 0, () => Text(() => error.Value).Wrap()));
                if (diagram.Value is not { } result) return Text(language.Get("markdown.mermaid_drawing"));
                float width = (float?)result["width"] ?? 1, height = (float?)result["height"] ?? 1;
                float scale = Math.Min(1, Math.Min(Math.Max(160, app.Size.Width - 48) / Math.Max(1, width), 600 / Math.Max(1, height)));
                return Image(SvgSource.FromText((string)result["svg"]!)).MaxWidth(width * scale)
                    .Height(Math.Max(1, height * scale)).AccessibleName(language.Get("markdown.mermaid_diagram"));
            }), Dynamic(() =>
                SubtleButton(language.Get(showSource.Value ? "markdown.mermaid_show_diagram" : "markdown.mermaid_show_source"),
                    () => showSource.Value = !showSource.Value).AlignSelf(Align.Start).FontSize(12)
                    .Visible(() => error.Value.Length == 0))).Gap(3).AlignItems(Align.Stretch);
        }

        private async Task Render(AppWindow app, CancellationToken cancel)
        {
            bool dark = app.Theme.IsDark;
            try
            {
                var result = await Connection.RenderDiagram(source, dark, cancel).ConfigureAwait(false);
                app.Post(() => { if (!cancel.IsCancellationRequested) diagram.Value = result; });
            }
            catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
            catch (Exception failure)
            {
                app.Post(() =>
                {
                    if (!cancel.IsCancellationRequested) error.Value =
                        language.Get("markdown.mermaid_error_detail").Replace("%{message}", failure.Message);
                });
            }
        }
    }
}

internal sealed partial class Connection
{
    internal static async Task<JsonNode?> RenderDiagram(string source, bool dark, CancellationToken cancel)
    {
#if IOS || ANDROID
        var args = new JsonObject { ["source"] = source, ["dark"] = dark };
        return await Task.Run(() => Call("diagram", argument: args.ToJsonString()), cancel).ConfigureAwait(false);
#else
        using var process = Launch("--render-mermaid", dark ? "dark" : "light");
        using var cleanup = cancel.Register(() =>
        {
            try { if (!process.HasExited) process.Kill(); }
            catch (InvalidOperationException) { }
            catch (System.ComponentModel.Win32Exception) { }
        });
        var output = process.StandardOutput.ReadToEndAsync(cancel);
        var diagnostic = process.StandardError.ReadToEndAsync(cancel);
        await process.StandardInput.WriteAsync(source.AsMemory(), cancel).ConfigureAwait(false);
        process.StandardInput.Close();
        await Task.WhenAll(output, diagnostic, process.WaitForExitAsync(cancel)).ConfigureAwait(false);
        if (process.ExitCode != 0) throw new IOException((await diagnostic).Trim());
        return JsonNode.Parse(await output);
#endif
    }
}
#endif

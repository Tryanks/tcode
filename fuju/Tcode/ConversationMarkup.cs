using System.Text.Json.Nodes;
#if TCODE_BROWSER
using System.Runtime.InteropServices.JavaScript;
#endif

namespace Tcode;

internal sealed partial class Connection
{
#if TCODE_BROWSER
    [JSImport("globalThis.tcodeBrowser.renderMarkup")]
    private static partial Task<string> BrowserMarkup(string request);
#else
    private static readonly SemaphoreSlim markupWorkers = new(2, 2);
#endif

    internal static async Task<JsonNode?> RenderMarkup(string kind, JsonObject args, CancellationToken cancel)
    {
        args["type"] = kind;
        string request = args.ToJsonString();
#if TCODE_BROWSER
        var reply = JsonNode.Parse(await BrowserMarkup(request).WaitAsync(cancel));
        if (reply is JsonObject obj && obj["error"] is { } why) throw new IOException(why.ToString());
        return reply;
#else
        await markupWorkers.WaitAsync(cancel).ConfigureAwait(false);
        try
        {
#if IOS || ANDROID
            return await Task.Run(() => Call("markup", argument: request), cancel).ConfigureAwait(false);
#else
            return await RunMarkupHelper(request, ["--render-markup", kind], cancel).ConfigureAwait(false);
#endif
        }
        finally { markupWorkers.Release(); }
#endif
    }

#if !TCODE_BROWSER && !IOS && !ANDROID
    private static async Task<JsonNode?> RunMarkupHelper(string input, string[] args, CancellationToken cancel)
    {
        using var process = Launch(args);
        using var cleanup = cancel.Register(() =>
        {
            try { if (!process.HasExited) process.Kill(); }
            catch (InvalidOperationException) { }
            catch (System.ComponentModel.Win32Exception) { }
        });
        var output = process.StandardOutput.ReadToEndAsync(cancel);
        var diagnostic = process.StandardError.ReadToEndAsync(cancel);
        await process.StandardInput.WriteAsync(input.AsMemory(), cancel).ConfigureAwait(false);
        process.StandardInput.Close();
        await Task.WhenAll(output, diagnostic, process.WaitForExitAsync(cancel)).ConfigureAwait(false);
        if (process.ExitCode != 0) throw new IOException((await diagnostic).Trim());
        return JsonNode.Parse(await output);
    }
#endif
}

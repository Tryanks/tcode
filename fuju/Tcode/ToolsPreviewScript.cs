using System.Text.Json.Nodes;
using Fuju;

namespace Tcode;

public sealed partial class Workspace
{
    private interface IPreviewScript
    {
        Task<JsonNode?> Script(string body, bool isolated);
        Task<string> Screenshot(bool fullPage, JsonNode? region);
    }

    private static readonly Lazy<string> PageAgent = new(() =>
    {
        using var stream = typeof(Workspace).Assembly.GetManifestResourceStream("Tcode.PreviewAgent.js")!;
        using var reader = new StreamReader(stream);
        return reader.ReadToEnd();
    });

    private readonly string previewClientId = Guid.NewGuid().ToString("N");
    private readonly Dictionary<ulong, CancellationTokenSource> previewCalls = [];
    private string previewOwner = "";
    private string? previewClaim;
    private (int W, int H)? previewSize;
    private TaskCompletionSource? previewLayout;
    private int previewLayoutFrames;
    private void AdvancePreviewLayout()
    {
        if (previewLayout != null && --previewLayoutFrames <= 0)
        {
            previewLayout.TrySetResult();
            previewLayout = null;
        }
    }
    private bool PreviewEnabled => !OperatingSystem.IsBrowser() && (bool?)Settings?["browser"]?["enabled"] != false;

    private JsonObject PreviewCanvas() => previewSize is { } size
        ? new() { ["mode"] = "fixed", ["width"] = size.W, ["height"] = size.H }
        : new() { ["mode"] = "fill" };

    private Rect PreviewBounds(Rect rect) =>
        previewSize is { } fixedSize
            ? new(rect.X, rect.Y, Math.Min(fixedSize.W, rect.Width), Math.Min(fixedSize.H, rect.Height))
            : rect;

    private JsonObject PreviewClient() => new() { ["client"] = new JsonObject
        { ["id"] = previewClientId, ["name"] = Environment.MachineName, ["on_host"] = IsLocalHost } };

    private void OfferPreview(IPreviewSurface? surface)
    {
        if (!PreviewEnabled || !ToolAllowed("preview") || ViewOnly || surface is not IPreviewScript || SessionId.Length == 0)
            return;
        previewOwner = SessionId;
        Subscribe("preview", PreviewClient());
        ClaimPreview(false);
    }

    private void ClaimPreview(bool takeOver)
    {
        if (previewOwner != SessionId || previewOwner.Length == 0)
            return;
        string renderer = ToolString(previewSession?["renderer"], "id");
        if (renderer == previewClientId || (renderer.Length > 0 && !takeOver) || previewClaim == SessionId && !takeOver)
            return;
        previewClaim = SessionId;
        Command("show_preview_here", new() { ["session_id"] = SessionId, ["client_id"] = previewClientId, ["take_over"] = takeOver });
    }

    private void ReportPreview(string url)
    {
        if (previewOwner != SessionId || previewOwner.Length == 0 || (ToolString(previewSession?["renderer"], "id") is { Length: > 0 } id && id != previewClientId))
            return;
        var tab = new JsonObject { ["url"] = url };
        if (previewSize is { } size)
            tab["canvas"] = new JsonArray(size.W, size.H);
        Command("report_preview_tabs", new()
        {
            ["session_id"] = SessionId, ["client_id"] = previewClientId, ["tabs"] = new JsonArray(tab),
        });
    }

    private void WithdrawPreview(IPreviewSurface? surface)
    {
        if (surface is not IPreviewScript || previewOwner.Length == 0)
            return;
        previewOwner = "";
        previewClaim = null;
        previewSize = null;
        previewLayout?.TrySetCanceled();
        previewLayout = null;
        foreach (var cancel in previewCalls.Values.ToArray())
        {
            cancel.Cancel();
            cancel.Dispose();
        }
        previewCalls.Clear();
        Unsubscribe("preview", PreviewClient());
    }

    private void CancelPreviewRequest(JsonNode item)
    {
        if (item["request_id"] is JsonValue v && previewCalls.TryGetValue(v.GetValue<ulong>(), out var cancel))
            cancel.Cancel();
    }

    private async Task HandlePreviewRequest(JsonNode item)
    {
        if (item["request_id"] is not JsonValue value)
            return;
        ulong id = value.GetValue<ulong>();
        var cancel = new CancellationTokenSource();
        if (!previewCalls.TryAdd(id, cancel))
        {
            cancel.Dispose();
            return;
        }
        JsonObject reply;
        try
        {
            if (previewSurface is not IPreviewScript script || ToolString(item, "session_id") != previewOwner || !PreviewEnabled)
                throw new InvalidOperationException(L("browser.disabled_error"));
            var request = item["request"];
            string name = request is JsonObject op ? op.First().Key : request?.ToString() ?? "";
            var args = request is JsonObject obj ? obj[name]?.DeepClone() as JsonObject ?? new() : new JsonObject();
            var token = cancel.Token;
            JsonNode? result;
            if (name is not ("Open" or "Navigate" or "Resize" or "Status"))
                await AwaitPreviewCommit(script, token);
            if (name == "Screenshot")
            {
                JsonNode? region = null;
                if (args["ref"] != null)
                    region = await InvokePage(script, id, "rect", args, token);
                var image = await script.Screenshot((bool?)args["full_page"] ?? false, region).WaitAsync(token);
                reply = new() { ["Ok"] = new JsonObject { ["Image"] = new JsonObject { ["mime"] = "image/png", ["data_base64"] = image } } };
            }
            else
            {
                result = await DispatchPreview(script, id, name, args, token);
                reply = new() { ["Ok"] = new JsonObject { ["Json"] = result } };
            }
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested)
        {
            if (previewCalls.Remove(id)) cancel.Dispose();
            return;
        }
        catch (Exception e)
        {
            reply = new() { ["Err"] = e.Message };
        }
        if (previewCalls.Remove(id)) cancel.Dispose();
        Command("preview_reply", new() { ["request_id"] = id, ["response"] = reply });
    }

    private async Task<JsonNode?> DispatchPreview(IPreviewScript script, ulong id, string name, JsonObject args, CancellationToken token)
    {
        switch (name)
        {
            case "Open":
            case "Navigate":
                var address = (string?)args["url"] ?? (string?)Settings?["browser"]?["home_url"];
                if (address != null)
                {
                    NavigatePreview(previewSurface!, address);
                }
                return new JsonObject { ["ok"] = true, ["url"] = PreviewAddress, ["loading"] = true };
            case "Resize":
                previewSize = args["width"] is JsonValue width && args["height"] is JsonValue height
                    ? (Math.Max(1, width.GetValue<int>()), Math.Max(1, height.GetValue<int>())) : null;
                // Native webviews allocate asynchronously after their parent moves. Complete
                // resize after the allocation so the next screenshot uses the requested viewport.
                previewLayout?.TrySetCanceled();
                previewLayout = new(TaskCreationOptions.RunContinuationsAsynchronously);
                previewLayoutFrames = 2;
                await previewLayout.Task.WaitAsync(token);
                ReportPreview(PreviewAddress);
                var canvas = PreviewCanvas();
                canvas["ok"] = true;
                return canvas;
            case "Evaluate":
                if ((bool?)Settings?["browser"]?["allow_evaluate"] == false)
                    throw new InvalidOperationException(L("browser.evaluate_disabled_error"));
                return await script.Script($"return await ({args["js"]});", false).WaitAsync(token);
        }
        string method = name switch
        {
            "Status" => "status", "Snapshot" => "snapshot", "Click" => "click", "Type" => "type",
            "Press" => "press", "Scroll" => "scroll", "WaitFor" => "wait",
            _ => throw new InvalidOperationException($"Unsupported preview operation {name}"),
        };
        foreach (var (wire, agent) in new[] { ("delta_x","deltaX"), ("delta_y","deltaY"), ("url_includes","urlIncludes"), ("timeout_ms","timeoutMs") })
            if (args.Remove(wire, out var v))
                args[agent] = v;
        var result = await InvokePage(script, id, method, args, token);
        if (result is JsonObject response)
        {
            if (name == "Status")
            {
                response["canvas"] = PreviewCanvas();
                if (previewNavigation is { } pending && !PreviewCommitted(ToolString(response, "url"), pending))
                {
                    response["url"] = pending.Intended;
                    response["loading"] = true;
                }
            }
        }
        if (name is "Snapshot" or "Status")
            await CheckPreviewInput(script, token);
        return result;
    }

    private static bool PreviewCommitted(string url, (string Intended, string? Previous) pending) =>
        url.Length > 0 && url != "about:blank" && (url != pending.Previous || url == pending.Intended);

    private async Task AwaitPreviewCommit(IPreviewScript script, CancellationToken token)
    {
        var deadline = Environment.TickCount64 + 15_000;
        while (previewNavigation is { } pending)
        {
            var page = await script.Script("return {url:location.href, loading:document.readyState==='loading'};", true).WaitAsync(token);
            if (PreviewCommitted(ToolString(page, "url"), pending) && !ToolBool(page, "loading"))
            {
                if (previewNavigation == pending) previewNavigation = null;
                return;
            }
            if (Environment.TickCount64 >= deadline)
                throw new TimeoutException(L("preview.starting"));
            await Task.Delay(50, token);
        }
    }

    private string InstallPreviewAgent() => $$"""
            if (!globalThis.__tcodePage) {
              const pending = new Map();
              Object.defineProperty(globalThis, '__tcodeFujuInput', { value: { pending:false } });
              Object.defineProperty(globalThis, '__tcodeFujuPending', { value: pending });
              {{PageAgent.Value}}(raw => {
                const entry = JSON.parse(raw);
                if (entry.t === 'input') globalThis.__tcodeFujuInput.pending = true;
                if (entry.t === 'reply') {
                  const call = pending.get(entry.id);
                  if (call) {
                    pending.delete(entry.id);
                    if (entry.ok) call.resolve(entry.value);
                    else call.reject(new Error(entry.error));
                  }
                }
              }, { nonce: {{JsonValue.Create(previewClientId)!.ToJsonString()}} }, null);
            }
            """;

    private async Task CheckPreviewInput(IPreviewScript script, CancellationToken token)
    {
        if (previewOwner.Length == 0) return;
        var poll = "const value=globalThis.__tcodeFujuInput;if (!value) return null;" +
                   "const pending=value.pending;value.pending=false;return pending;";
        var result = await script.Script(poll, true).WaitAsync(token);
        if (result == null && previewSurface == script)
        {
            // The page has navigated to a new document since its last check.
            await script.Script(InstallPreviewAgent() + "\nreturn true;", true).WaitAsync(token);
        }
        else if (result?.GetValue<bool>() == true && previewSurface == script && previewOwner == SessionId)
            Command("report_preview_input", new() { ["session_id"] = previewOwner, ["client_id"] = previewClientId });
    }

    private Task<JsonNode?> InvokePage(IPreviewScript script, ulong id, string method, JsonNode args, CancellationToken token)
    {
        var body = InstallPreviewAgent() + $$"""

            return await new Promise((resolve, reject) => {
              __tcodeFujuPending.set({{id}}, {resolve, reject});
              __tcodePage.call({{id}}, {{JsonValue.Create(method)!.ToJsonString()}}, {{args.ToJsonString()}});
            });
            """;
        return script.Script(body, true).WaitAsync(token);
    }
}

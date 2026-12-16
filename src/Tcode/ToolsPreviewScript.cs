using System.Text.Json.Nodes;
using Fuju;

namespace Tcode;

public sealed partial class Workspace
{
    internal interface IPreviewScript
    {
        Task<JsonNode?> Script(string body, bool isolated);
        Task<string> Screenshot(bool fullPage, JsonNode? region);
        bool Loading { get; }
        string? Failure { get; }
    }

    private sealed partial class PreviewPage
    {
        private (string Intended, string? Previous)? previewNavigation;
        private string address = "";
        private readonly JsonArray tabs;
        private (int W, int H)? previewSize;
        private readonly Workspace host;
        internal string Thread { get; }

        internal PreviewPage(Workspace host, string thread, JsonArray tabs)
        {
            this.host = host;
            Thread = thread;
            this.tabs = tabs;
            var tab = ToolItems(tabs).FirstOrDefault();
            address = ToolString(tab, "url");
            if (tab?["canvas"] is JsonArray { Count: 2 } size && (int?)size[0] is > 0 and int w &&
                (int?)size[1] is > 0 and int h) previewSize = (w, h);
        }

        internal void Navigate(string value)
        {
            if (host.PreviewUri(value) is not { } uri) throw new InvalidOperationException(host.Error);
            if (!host.IsLocalHost && Slot == null)
                throw new InvalidOperationException(host.L("preview.remote_isolation_unavailable"));
            var surface = Surface ?? throw new InvalidOperationException(host.L("preview.starting"));
            previewNavigation = (uri.AbsoluteUri, surface.Address);
            surface.Navigate(uri.AbsoluteUri);
            ShowAddress(uri.AbsoluteUri);
        }

        internal void Control(Action<IPreviewSurface> action)
        {
            if (Surface == null) return;
            previewNavigation = null;
            action(Surface);
        }

        private void ShowAddress(string url)
        {
            address = url;
            viewport?.ShowAddress(url);
            ReportPreview();
        }

        private void ReportPreview()
        {
            if (Closed.IsCancellationRequested || !host.previewTabs.ContainsKey(Thread)) return;
            var tab = new JsonObject();
            if (address.Length > 0) tab["url"] = address;
            if (previewSize is { } size) tab["canvas"] = new JsonArray(size.W, size.H);
            if (tabs.Count > 0 && JsonNode.DeepEquals(tabs[0], tab)) return;
            if (tab.Count == 0)
            {
                if (tabs.Count == 0) return;
                tabs.RemoveAt(0);
            }
            else if (tabs.Count == 0) tabs.Add((JsonNode)tab);
            else tabs[0] = tab;
            host.Command("report_preview_tabs", new()
            {
                ["session_id"] = Thread, ["client_id"] = host.previewClientId, ["tabs"] = tabs.DeepClone(),
            });
        }

        internal async Task<JsonObject> Invoke(string name, JsonObject args, CancellationToken token)
        {
            requests++;
            try
            {
                var script = await ready.Task.WaitAsync(token);
                token.ThrowIfCancellationRequested();
                if (script == null || failure.Length > 0) throw new InvalidOperationException(failure);
                return await Execute(script, name, args, token);
            }
            finally
            {
                requests--;
                if (viewport == null) host.window.Post(ReleaseIdle);
            }
        }

        private async Task<JsonObject> Execute(IPreviewScript script, string name, JsonObject args, CancellationToken token)
        {
            if (name is not ("Open" or "Navigate" or "Resize" or "Status" or "WaitFor"))
                await AwaitPreviewCommit(script, token);
            if (name == "Screenshot")
            {
                JsonNode? region = null;
                if (args["ref"] != null)
                    region = await new PreviewDocument(script.Script).Invoke("rect", args, token);
                var image = await script.Screenshot((bool?)args["full_page"] ?? false, region).WaitAsync(token);
                return new() { ["Image"] = new JsonObject { ["mime"] = "image/png", ["data_base64"] = image } };
            }
            var result = await DispatchPreview(script, name, args, token);
            return new() { ["Json"] = result };
        }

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

        private JsonObject PreviewCanvas() => previewSize is { } size
            ? new() { ["mode"] = "fixed", ["width"] = size.W, ["height"] = size.H }
            : new() { ["mode"] = "fill" };

        private Rect PreviewBounds(Rect rect) =>
            previewSize is { } fixedSize
                ? new(rect.X, rect.Y, Math.Min(fixedSize.W, rect.Width), Math.Min(fixedSize.H, rect.Height))
                : rect;

        private async Task<JsonNode?> DispatchPreview(IPreviewScript script, string name, JsonObject args, CancellationToken token)
        {
            switch (name)
            {
                case "Open":
                case "Navigate":
                    var destination = (string?)args["url"] ?? (string?)host.Settings?["browser"]?["home_url"];
                    if (!string.IsNullOrWhiteSpace(destination)) Navigate(destination);
                    return new JsonObject { ["ok"] = true, ["url"] = address, ["loading"] = true };
                case "Resize":
                    previewSize = args["width"] is JsonValue width && args["height"] is JsonValue height
                        ? (Math.Max(1, width.GetValue<int>()), Math.Max(1, height.GetValue<int>())) : null;
                    // Native webviews allocate asynchronously after their parent moves. Complete
                    // resize after the allocation so the next screenshot uses the requested viewport.
                    previewLayout?.TrySetCanceled();
                    previewLayout = new(TaskCreationOptions.RunContinuationsAsynchronously);
                    previewLayoutFrames = 2;
                    await previewLayout.Task.WaitAsync(token);
                    ReportPreview();
                    var canvas = PreviewCanvas();
                    canvas["ok"] = true;
                    canvas["note"] = previewSize == null ? "preview fills the available panel" : "fixed canvas is clamped to the panel if larger";
                    return canvas;
                case "WaitFor":
                    return await new PreviewDocument(script.Script).WaitFor(args,
                        url => previewNavigation is not { } loading || PreviewCommitted(url, loading),
                        () => script.Failure, token);
                case "Evaluate":
                    if ((bool?)host.Settings?["browser"]?["allow_evaluate"] == false)
                        throw new InvalidOperationException(host.L("browser.evaluate_disabled_error"));
                    return await script.Script($"return await ({args["js"]});", false).WaitAsync(token);
            }
            string method = name switch
            {
                "Status" => "status", "Snapshot" => "snapshot", "Click" => "click", "Type" => "type",
                "Press" => "press", "Scroll" => "scroll",
                _ => throw new InvalidOperationException($"Unsupported preview operation {name}"),
            };
            var result = await new PreviewDocument(script.Script).Invoke(method, args, token);
            token.ThrowIfCancellationRequested();
            // Stopping a transfer can leave the DOM interactive indefinitely.
            if (name is "Status" or "Snapshot") result["loading"] = script.Loading;
            if (name == "Status")
            {
                result["canvas"] = PreviewCanvas();
                if (script.Failure is { } failure)
                {
                    if (previewNavigation is { } failed) result["url"] = failed.Intended;
                    result["load_error"] = failure;
                    result["error"] = failure;
                    result["loading"] = false;
                }
                else if (previewNavigation is { } pending && !PreviewCommitted(ToolString(result, "url"), pending))
                {
                    result["url"] = pending.Intended;
                    result["loading"] = true;
                }
            }
            if (name is "Snapshot" or "Status")
                await CheckPreviewInput(script, token);
            return result;
        }

        private static bool PreviewCommitted(string url, (string Intended, string? Previous) pending) =>
            url.Length > 0 && (url == pending.Intended || url != "about:blank" && url != pending.Previous);

        private async Task AwaitPreviewCommit(IPreviewScript script, CancellationToken token)
        {
            if (script.Failure is { } failure) throw new InvalidOperationException(failure);
            var deadline = Environment.TickCount64 + 15_000;
            while (previewNavigation is { } pending)
            {
                if (script.Failure is { } error) throw new InvalidOperationException(error);
                var page = await script.Script("return {url:location.href, loading:document.readyState==='loading'};", true).WaitAsync(token);
                if (PreviewCommitted(ToolString(page, "url"), pending) && !ToolBool(page, "loading"))
                {
                    if (previewNavigation == pending) previewNavigation = null;
                    return;
                }
                if (Environment.TickCount64 >= deadline)
                    throw new TimeoutException(host.L("preview.starting"));
                await Task.Delay(50, token);
            }
        }

        private async Task CheckPreviewInput(IPreviewScript script, CancellationToken token)
        {
            if (viewport == null || !host.previewTabs.ContainsKey(Thread)) return;
            if (await new PreviewDocument(script.Script).TakeInput(token)) UserActed();
        }

        internal void UserActed()
        {
            if (!Closed.IsCancellationRequested && host.previewTabs.ContainsKey(Thread))
                host.Command("report_preview_input", new() { ["session_id"] = Thread, ["client_id"] = host.previewClientId });
        }
    }
}

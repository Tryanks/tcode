#if TCODE_WEBVIEW2
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;
using System.Runtime.Versioning;
using DirectN;
using DirectN.Extensions.Com;
using WebView2;
using WebView2.Utilities;

namespace Tcode;

public sealed partial class Workspace
{
    [SupportedOSPlatform("windows")]
    private sealed class WindowsPreview : IPreviewSurface, IPreviewScript
    {
        private IComObject<ICoreWebView2Controller>? controller;
        private IComObject<ICoreWebView2>? webview;
        private bool closed;
        private string? destination;
        private RECT bounds;

        public static WindowsPreview? Open(nint handle)
        {
            if (WebView2Utilities.GetAvailableCoreWebView2BrowserVersionString() is null)
                return null;
            var instance = new WindowsPreview();
            instance.Initializing = instance.Initialize(handle);
            return instance;
        }

        private Task Initializing { get; set; } = Task.CompletedTask;

        private async Task Initialize(nint handle)
        {
            var profile = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Tcode", "Preview");
            using var environment = await WebView2.Functions.CreateCoreWebView2EnvironmentWithOptionsAsync(null, profile, null);
            if (closed || environment is null)
                return;
            var created = await environment.CreateCoreWebView2ControllerAsync(handle);
            if (created == null)
                return;
            if (closed)
            {
                created.Object.Close();
                created.Dispose();
                return;
            }
            controller = created;
            controller.Bounds = bounds;
            webview = controller.CoreWebView2;
            if (destination != null)
                webview?.Navigate(destination);
        }

        public void Pump()
        {
            if (Initializing.IsFaulted)
                throw Initializing.Exception!.GetBaseException();
        }

        public void Move(Fuju.Rect rect, float scale, float windowHeight)
        {
            bounds = new RECT((int)MathF.Round(rect.X * scale), (int)MathF.Round(rect.Y * scale),
                (int)MathF.Round((rect.X + rect.Width) * scale), (int)MathF.Round((rect.Y + rect.Height) * scale));
            controller?.Bounds = bounds;
        }

        private async Task<JsonNode> DevTools(string method, JsonObject args)
        {
            await Initializing;
            if (webview is null || closed)
                throw new InvalidOperationException("WebView2 is unavailable");
            string? raw = await webview.CallDevToolsProtocolMethodAsync(method, args.ToJsonString());
            return JsonNode.Parse(raw ?? "{}")!;
        }

        public async Task<JsonNode?> Script(string body, bool isolated)
        {
            var args = new JsonObject
            {
                ["expression"] = "(async () => {" + body + "})()", ["awaitPromise"] = true, ["returnByValue"] = true,
            };
            if (isolated)
            {
                var tree = await DevTools("Page.getFrameTree", new());
                var world = await DevTools("Page.createIsolatedWorld", new()
                {
                    ["frameId"] = (string?)tree["frameTree"]?["frame"]?["id"], ["worldName"] = "tcode",
                });
                args["contextId"] = world["executionContextId"]?.DeepClone();
            }
            var result = await DevTools("Runtime.evaluate", args);
            if (result["exceptionDetails"] is JsonNode error)
                throw new InvalidOperationException((string?)error["exception"]?["description"] ?? (string?)error["text"]);
            return result["result"]?["value"]?.DeepClone();
        }

        public async Task<string> Screenshot(bool fullPage, JsonNode? region)
        {
            var args = new JsonObject { ["format"] = "png", ["captureBeyondViewport"] = fullPage };
            if (region != null)
            {
                var box = VisibleElement(region);
                args["clip"] = new JsonObject
                {
                    ["x"] = box.X + ((double?)region["scrollX"] ?? 0), ["y"] = box.Y + ((double?)region["scrollY"] ?? 0),
                    ["width"] = box.Width, ["height"] = box.Height, ["scale"] = 1,
                };
            }
            else if (fullPage)
            {
                var metrics = await DevTools("Page.getLayoutMetrics", new());
                if (metrics["cssContentSize"]?.DeepClone() is JsonObject content)
                {
                    content["scale"] = 1;
                    args["clip"] = content;
                }
            }
            var capture = await DevTools("Page.captureScreenshot", args);
            var data = (string?)capture["data"];
            if (string.IsNullOrEmpty(data) || data.Length > 15 * 1024 * 1024)
                throw new InvalidOperationException("WebView2 screenshot is unavailable or too large");
            return data;
        }

        public string? Address => webview?.Source;
        public void Navigate(string address)
        {
            destination = address;
            webview?.Navigate(address);
        }
        public void Back() => webview?.GoBack();
        public void Forward() => webview?.GoForward();
        public void Stop() => webview?.Stop();
        public void Reload() => webview?.Reload();
        public void Dispose()
        {
            closed = true;
            webview?.Dispose();
            controller?.Object.Close();
            controller?.Dispose();
        }
    }
}
#endif

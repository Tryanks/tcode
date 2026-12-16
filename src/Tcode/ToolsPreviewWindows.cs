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
        private CoreWebView2Events? events;
        private ulong navigation;
        public bool Loading { get; private set; }
        public string? Failure { get; private set; }
        private bool closed, visible;
        private string? destination;
        private DirectoryInfo? temporaryProfile;
        private RECT bounds;

        public static WindowsPreview? Open(nint handle, Uri? proxy, string bootstrap)
        {
            if (WebView2Utilities.GetAvailableCoreWebView2BrowserVersionString() is null)
                return null;
            var instance = new WindowsPreview();
            instance.Initializing = instance.Initialize(handle, proxy, bootstrap);
            return instance;
        }

        private Task Initializing { get; set; } = Task.CompletedTask;

        private async Task Initialize(nint handle, Uri? proxy, string bootstrap)
        {
            using var options = new CoreWebView2EnvironmentOptions();
            var profile = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Tcode", "Preview");
            if (proxy != null)
            {
                temporaryProfile = Directory.CreateTempSubdirectory("tcode-preview-");
                profile = temporaryProfile.FullName;
                string arguments =
                    $"--proxy-server={proxy.GetLeftPart(UriPartial.Authority)} --proxy-bypass-list=<-loopback> --disable-quic " +
                    "--force-webrtc-ip-handling-policy=disable_non_proxied_udp";
                var pointer = Marshal.StringToCoTaskMemUni(arguments);
                try { Marshal.ThrowExceptionForHR(options.put_AdditionalBrowserArguments(new PWSTR(pointer)).Value); }
                finally { Marshal.FreeCoTaskMem(pointer); }
            }
            using var environment = await WebView2.Functions.CreateCoreWebView2EnvironmentWithOptionsAsync(null, profile, options);
            if (closed || environment is null)
                return;
            IComObject<ICoreWebView2Controller>? created;
            if (proxy == null) created = await environment.CreateCoreWebView2ControllerAsync(handle);
            else
            {
                using var privateOptions = environment.CreateCoreWebView2ControllerOptions()
                    ?? throw new InvalidOperationException("WebView2 private profiles are unavailable");
                privateOptions.IsInPrivateModeEnabled = true;
                created = await environment.CreateCoreWebView2ControllerWithOptionsAsync(handle, privateOptions);
            }
            if (created == null) throw new InvalidOperationException("WebView2 could not create its controller");
            if (closed)
            {
                created.Object.Close();
                created.Dispose();
                return;
            }
            controller = created;
            controller.Bounds = bounds;
            controller.IsVisible = visible;
            webview = controller.CoreWebView2;
            if (webview == null) throw new InvalidOperationException("WebView2 is unavailable");
            events = new CoreWebView2Events(webview);
            events.NavigationStarting += (_, e) =>
            {
                navigation = e.NavigationId;
                Loading = true;
                Failure = null;
            };
            events.NavigationCompleted += (_, e) =>
            {
                if (e.NavigationId != navigation) return;
                Loading = false;
                if (!e.IsSuccess &&
                    e.WebErrorStatus != COREWEBVIEW2_WEB_ERROR_STATUS.COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED)
                    Failure = e.WebErrorStatus.ToString();
            };
            await webview.CallDevToolsProtocolMethodAsync("Page.addScriptToEvaluateOnNewDocument",
                new JsonObject { ["source"] = bootstrap, ["worldName"] = "tcode" }.ToJsonString());
            await webview.CallDevToolsProtocolMethodAsync("Page.addScriptToEvaluateOnNewDocument",
                new JsonObject { ["source"] = PreviewDocument.ConsoleObserver }.ToJsonString());
            if (!closed && destination != null)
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
            Failure = null;
            destination = address;
            webview?.Navigate(address);
        }
        public void SetVisible(bool show)
        {
            visible = show;
            controller?.IsVisible = show;
        }
        public void Back() => webview?.GoBack();
        public void Forward() => webview?.GoForward();
        public void Stop() => webview?.Stop();
        public void Reload() => webview?.Reload();
        public void Dispose()
        {
            closed = true;
            events?.Dispose();
            webview?.Dispose();
            controller?.Object.Close();
            controller?.Dispose();
            if (temporaryProfile is { } directory) _ = RemoveProfile(directory);
        }

        private static async Task RemoveProfile(DirectoryInfo directory)
        {
            // The WebView2 browser process releases its profile after its last controller closes.
            for (int attempt = 0; attempt < 30; attempt++)
            {
                try { directory.Delete(true); return; }
                catch (DirectoryNotFoundException) { return; }
                catch (IOException) { }
                catch (UnauthorizedAccessException) { }
                await Task.Delay(1000).ConfigureAwait(false);
            }
        }
    }
}
#endif

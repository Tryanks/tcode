#if TCODE_WEBVIEW2
using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using DirectN;
using DirectN.Extensions.Com;
using WebView2;
using WebView2.Utilities;

namespace Tcode;

public sealed partial class Workspace
{
    [SupportedOSPlatform("windows")]
    private sealed class WindowsPreview : IPreviewSurface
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

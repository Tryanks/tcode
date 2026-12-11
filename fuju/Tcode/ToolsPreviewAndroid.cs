#if ANDROID
using Android.Runtime;
using Android.Views;
using Android.Webkit;
using Android.Widget;
using Fuju;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class AndroidPreview(Android.Webkit.WebView view, ViewGroup container) : IPreviewSurface
    {
        public static AndroidPreview? Open(nint handle)
        {
            var host = Java.Lang.Object.GetObject<View>(handle, JniHandleOwnership.DoNotTransfer);
            if (host?.Parent is not ViewGroup parent || host.Context is not { } context)
                return null;
            var view = new Android.Webkit.WebView(context);
            view.SetWebViewClient(new WebViewClient());
            view.Settings.JavaScriptEnabled = true;
            view.Settings.DomStorageEnabled = true;
            view.Settings.AllowFileAccess = false;
            view.Settings.AllowContentAccess = false;
            parent.AddView(view, new FrameLayout.LayoutParams(1, 1));
            return new(view, parent);
        }

        public void Move(Rect rect, float scale, float windowHeight)
        {
            view.LayoutParameters = new FrameLayout.LayoutParams(
                Math.Max(1, (int)Math.Round(rect.Width * scale)), Math.Max(1, (int)Math.Round(rect.Height * scale)))
            {
                LeftMargin = (int)Math.Round(rect.X * scale), TopMargin = (int)Math.Round(rect.Y * scale),
            };
        }
        public string? Address => view.Url;
        public void Navigate(string url) => view.LoadUrl(url);
        public void Back() { if (view.CanGoBack()) view.GoBack(); }
        public void Forward() { if (view.CanGoForward()) view.GoForward(); }
        public void Reload() => view.Reload();
        public void Stop() => view.StopLoading();
        public void Dispose()
        {
            container.RemoveView(view);
            view.StopLoading();
            view.Destroy();
            view.Dispose();
        }
    }
}
#endif

#if ANDROID
using Android.Runtime;
using Android.Views;
using Android.Webkit;
using Android.Widget;
using AndroidX.WebKit;
using Fuju;
using System.Text.Json.Nodes;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class AndroidPreview(Android.Webkit.WebView view, ViewGroup container, string profile, bool remote)
        : IPreviewSurface, IPreviewScript
    {
        private const string ProfilePrefix = "tcode-preview-";
        // WebView's proxy override covers every WebView in the process. Creation, its
        // completion callbacks, and view destruction all run on Android's main thread.
        private static int localViews;
        private static bool remoteLease;
        private static bool configured;
        private readonly TaskCompletionSource ready = new(TaskCreationOptions.RunContinuationsAsynchronously);
        private bool overridePending;
        private string? queuedUrl;

        public static AndroidPreview? Open(nint handle, Uri? proxy, string? slot)
        {
            var host = Java.Lang.Object.GetObject<View>(handle, JniHandleOwnership.DoNotTransfer);
            if (host?.Parent is not ViewGroup parent || host.Context is not { } context || remoteLease)
                return null;
            if (proxy != null && (localViews != 0 || string.IsNullOrEmpty(slot) || proxy.Scheme != "http"
                || proxy.Host != "127.0.0.1" || proxy.Port <= 0 || proxy.PathAndQuery != "/" || proxy.UserInfo.Length != 0))
                return null;

            AndroidPreview? surface = null;
            Android.Webkit.WebView? view = null;
            string? profile = null;
            try
            {
                if (!configured)
                {
                    // Keep previews apart from WebView data and service workers left by earlier clients.
                    Android.Webkit.WebView.SetDataDirectorySuffix("tcode-fuju-preview");
                    configured = true;
                }
                if (!WebViewFeature.IsFeatureSupported(WebViewFeature.MultiProfile!) ||
                    proxy != null && !WebViewFeature.IsFeatureSupported(WebViewFeature.ProxyOverride!)) return null;
                if (localViews == 0) ClearAbandonedProfiles();

                profile = ProfilePrefix + (slot ?? "local") + "-" + Guid.NewGuid().ToString("N");
                view = new Android.Webkit.WebView(context);
                WebViewCompat.SetProfile(view, profile);
                view.Settings.JavaScriptEnabled = true;
                view.Settings.DomStorageEnabled = true;
                view.Settings.AllowFileAccess = false;
                view.Settings.AllowContentAccess = false;
                view.Settings.MixedContentMode = MixedContentHandling.NeverAllow;
                parent.AddView(view, new FrameLayout.LayoutParams(1, 1));

                surface = new(view, parent, profile, proxy != null);
                view.SetWebViewClient(new Navigation(surface));
                if (proxy == null)
                {
                    localViews++;
                    surface.Ready();
                }
                else
                {
                    remoteLease = true;
                    surface.InstallProxy(proxy);
                }
                return surface;
            }
            catch (Java.Lang.RuntimeException)
            {
                if (surface != null) surface.Dispose();
                else if (view != null)
                {
                    if (view.Parent != null) parent.RemoveView(view);
                    view.Destroy();
                    view.Dispose();
                    if (profile != null) DeleteProfile(profile);
                }
                return null;
            }
        }

        private static void ClearAbandonedProfiles()
        {
            foreach (var name in IProfileStore.Instance!.AllProfileNames!.Where(n => n.StartsWith(ProfilePrefix, StringComparison.Ordinal)).ToArray())
                DeleteProfile(name);
        }

        private static void DeleteProfile(string name)
        {
            try { IProfileStore.Instance!.DeleteProfile(name); }
            catch (Java.Lang.IllegalStateException)
            {
                // A provider finishing WebView destruction can still consider it live. The
                // name is unique and the next opening retries deletion without loading it.
            }
        }

        private void InstallProxy(Uri endpoint)
        {
            using var rules = new ProxyConfig.Builder();
            rules.AddProxyRule(endpoint.GetLeftPart(UriPartial.Authority));
            rules.RemoveImplicitRules();
            using var config = rules.Build()!;
            overridePending = true;
            try
            {
                ProxyController.Instance!.SetProxyOverride(config, view.Context!.MainExecutor!, new Java.Lang.Runnable(() =>
                {
                    overridePending = false;
                    if (disposed) ClearProxy(); else Ready();
                }));
            }
            catch { overridePending = false; throw; }
        }

        private readonly Java.Util.Concurrent.IExecutor main = container.Context!.MainExecutor!;

        private void ClearProxy()
        {
            // Hold the lease until WebView confirms the old routes were removed.
            try { ProxyController.Instance!.ClearProxyOverride(main, new Java.Lang.Runnable(() => remoteLease = false)); }
            catch (Java.Lang.RuntimeException) { /* Prevent the next view from using a previous machine's routes. */ }
        }

        private void Ready()
        {
            ready.TrySetResult();
            if (queuedUrl != null) { view.LoadUrl(queuedUrl); queuedUrl = null; }
        }

        public void Move(Rect rect, float scale, float windowHeight)
        {
            view.LayoutParameters = new FrameLayout.LayoutParams(
                Math.Max(1, (int)Math.Round(rect.Width * scale)), Math.Max(1, (int)Math.Round(rect.Height * scale)))
            {
                LeftMargin = (int)Math.Round(rect.X * scale), TopMargin = (int)Math.Round(rect.Y * scale),
            };
        }
        public void SetVisible(bool visible)
        {
            if (!visible) view.ClearFocus();
            view.Visibility = visible ? ViewStates.Visible : ViewStates.Invisible;
        }

        private sealed class Navigation(AndroidPreview owner) : WebViewClient
        {
            public override void OnPageStarted(Android.Webkit.WebView? view, string? url, Android.Graphics.Bitmap? favicon)
            {
                owner.Failure = null;
                owner.Loading = true;
            }

            public override void OnPageFinished(Android.Webkit.WebView? view, string? url)
            {
                if (url == view?.Url) owner.Loading = false;
            }

            public override void OnReceivedError(Android.Webkit.WebView? view, IWebResourceRequest? request, WebResourceError? error)
            {
                if (request?.IsForMainFrame == true && error != null)
                    owner.Failure = error.Description?.ToString() ?? error.ErrorCode.ToString();
            }
        }

        public bool Loading { get; private set; }
        public string? Failure { get; private set; }
        public string? Address => view.Url;
        public void Navigate(string url)
        {
            if (disposed) return;
            Failure = null;
            if (ready.Task.IsCompletedSuccessfully) view.LoadUrl(url);
            else queuedUrl = url;
        }
        public void Back() { if (view.CanGoBack()) view.GoBack(); }
        public void Forward() { if (view.CanGoForward()) view.GoForward(); }
        public void Reload() => view.Reload();
        public void Stop()
        {
            queuedUrl = null;
            view.StopLoading();
            Loading = false;
        }
        private sealed class ResultCallback(TaskCompletionSource<string?> reply) : Java.Lang.Object, IValueCallback
        {
            public void OnReceiveValue(Java.Lang.Object? value) => reply.TrySetResult(value?.ToString());
        }

        private async Task<JsonNode?> Eval(string code)
        {
            var completion = new TaskCompletionSource<string?>(TaskCreationOptions.RunContinuationsAsynchronously);
            using var callback = new ResultCallback(completion);
            view.EvaluateJavascript(code, callback);
            var text = await completion.Task.WaitAsync(TimeSpan.FromSeconds(5));
            return string.IsNullOrEmpty(text) ? null : JsonNode.Parse(text);
        }

        public async Task<JsonNode?> Script(string body, bool isolated)
        {
            await ready.Task.WaitAsync(TimeSpan.FromSeconds(10));
            var slot = JsonValue.Create("tcodeNative" + Guid.NewGuid().ToString("N"))!.ToJsonString();
            var script = "(function () {const box = {}; Object.defineProperty(globalThis," + slot
                + ",{value:box,configurable:true}); (async()=>{" + body
                + "})().then(v=>{box.ok=true;box.value=v}, e=>{box.ok=false;box.reason=String(e)});return true})()";
            await Eval(script);
            long until = Environment.TickCount64 + 120_000;
            while (!disposed && Environment.TickCount64 < until)
            {
                var reply = await Eval("(() => {const v=globalThis[" + slot + "];if(!v)return {ok:false,reason:'Page navigated'};"
                    + "if(v.ok===undefined)return null;delete globalThis[" + slot + "];return v;})()");
                if (reply != null)
                {
                    if (reply["ok"]?.GetValue<bool>() == true) return reply["value"]?.DeepClone();
                    throw new InvalidOperationException((string?)reply["reason"]);
                }
                await Task.Delay(32);
            }
            throw new TimeoutException("The preview page did not answer.");
        }

        public Task<string> Screenshot(bool fullPage, JsonNode? region)
        {
            if (fullPage && region == null)
                throw new InvalidOperationException("Android WebView can capture the viewport or a visible element.");
            int x = 0, y = 0, w = view.Width, h = view.Height;
            if (region != null)
            {
                var r = VisibleElement(region);
                double dpr = (double?)region["dpr"] ?? 1;
                x = (int)Math.Round(r.X * dpr); y = (int)Math.Round(r.Y * dpr);
                w = (int)Math.Round(r.Width * dpr); h = (int)Math.Round(r.Height * dpr);
            }
            if (w <= 0 || h <= 0 || (long)w * h > 16_000_000)
                throw new InvalidOperationException("The preview screenshot has an unsupported size.");
            using var bitmap = Android.Graphics.Bitmap.CreateBitmap(w, h, Android.Graphics.Bitmap.Config.Argb8888!);
            using var canvas = new Android.Graphics.Canvas(bitmap);
            canvas.Translate(-view.ScrollX - x, -view.ScrollY - y);
            view.Draw(canvas);
            using var stream = new MemoryStream();
            if (!bitmap.Compress(Android.Graphics.Bitmap.CompressFormat.Png!, 100, stream) || stream.Length > 11 * 1024 * 1024)
                throw new IOException("Could not encode the preview screenshot");
            return Task.FromResult(Convert.ToBase64String(stream.GetBuffer(), 0, (int)stream.Length));
        }

        private bool disposed;
        public void Dispose()
        {
            if (disposed) return;
            disposed = true;
            ready.TrySetCanceled();
            queuedUrl = null;
            container.RemoveView(view);
            view.StopLoading();
            view.Destroy();
            view.Dispose();
            DeleteProfile(profile);
            if (remote) { if (!overridePending) ClearProxy(); }
            else localViews--;
        }
    }
}
#endif

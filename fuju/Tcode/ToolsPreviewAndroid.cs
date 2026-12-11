#if ANDROID
using Android.Runtime;
using Android.Views;
using Android.Webkit;
using Android.Widget;
using Fuju;
using System.Text.Json.Nodes;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class AndroidPreview(Android.Webkit.WebView view, ViewGroup container) : IPreviewSurface, IPreviewScript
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
            disposed = true;
            container.RemoveView(view);
            view.StopLoading();
            view.Destroy();
            view.Dispose();
        }
    }
}
#endif

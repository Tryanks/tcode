using System.Runtime.InteropServices;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private interface IPreviewSurface : IDisposable
    {
        void Move(Rect rect, float scale, float windowHeight);
        void Navigate(string address);
        void Back();
        void Forward();
        void Reload();
        void Stop();
        string? Address { get; }
        void Pump() { }
    }

    private sealed class PreviewViewport(Workspace workspace) : Component
    {
        protected override Node Build()
        {
            var window = AppWindow.Current;
            workspace.previewSurface = TryOpen(window.NativeHandle);
            var surface = workspace.previewSurface;
            workspace.SetPreviewReady(surface != null);
            workspace.OfferPreview(surface);
            if (surface == null)
                return Text(workspace.L("preview.unavailable_hint")).Wrap();
            Unmounted.Register(() =>
            {
                workspace.WithdrawPreview(surface);
                surface.Dispose();
                if (workspace.previewSurface == surface)
                {
                    workspace.previewSurface = null;
                    workspace.PreviewReady = false;
                }
            });
            _ = UpdateSurface(surface, window);
            var address = Reactive.Untracked(() => workspace.PreviewAddress);
            if (address.Length > 0)
                _ = workspace.OpenPreview(address);
            return Stack().Grow();
        }

        private async Task UpdateSurface(IPreviewSurface surface, AppWindow window)
        {
            var timer = new PeriodicTimer(TimeSpan.FromMilliseconds(32));
            Unmounted.Register(timer.Dispose);
            Rect lastBounds = default;
            float lastScale = 0;
            string? lastUrl = null;
            long nextInputCheck = Environment.TickCount64;
            Task? inputCheck = null;
            try
            {
                while (await timer.WaitForNextTickAsync(Unmounted))
                {
                    var bounds = BoundsInWindow;
                    float scale = WindowHost?.Scale ?? 1;
                    bounds = workspace.PreviewBounds(bounds);
                    if (bounds.Width > 0 && bounds.Height > 0 && (bounds != lastBounds || scale != lastScale))
                    {
                        surface.Move(bounds, scale, window.Size.Height);
                        lastBounds = bounds;
                        lastScale = scale;
                    }
                    surface.Pump();
                    if (surface is IPreviewScript script && Environment.TickCount64 >= nextInputCheck && inputCheck?.IsCompleted != false)
                    {
                        nextInputCheck = Environment.TickCount64 + 700;
                        inputCheck = PollUserInput(script);
                    }
                    var address = surface.Address;
                    if (!string.IsNullOrWhiteSpace(address) && address != lastUrl && address != "about:blank")
                    {
                        lastUrl = address;
                        workspace.PreviewAddress = workspace.OriginalPreviewAddress(address);
                        workspace.ReportPreview(workspace.PreviewAddress);
                    }
                }
            }
            catch (OperationCanceledException) { }
            catch (Exception ex)
            {
                workspace.WithdrawPreview(surface);
                workspace.SetPreviewReady(false);
                workspace.Error = ex.Message;
            }
        }

        private async Task PollUserInput(IPreviewScript script)
        {
            try { await workspace.CheckPreviewInput(script, Unmounted); }
            catch (OperationCanceledException) { }
            catch (Exception)
            {
                // Navigation can retire a script world between scheduling and dispatch.
                // The next tick attaches to the replacement document.
            }
        }

        private static IPreviewSurface? TryOpen(nint parent)
        {
            if (parent == 0)
                return null;
            try
            {
#if ANDROID
                if (OperatingSystem.IsAndroid())
                    return AndroidPreview.Open(parent);
#endif
#if TCODE_WEBVIEW2
                if (OperatingSystem.IsWindows())
                    return WindowsPreview.Open(parent);
#endif
                if (OperatingSystem.IsMacOS() || OperatingSystem.IsIOS())
                    return ApplePreview.Open(parent);
                if (OperatingSystem.IsLinux() && (nuint)parent <= uint.MaxValue)
                    return X11Preview.Open(parent);
            }
            catch (DllNotFoundException) { }
            catch (EntryPointNotFoundException) { }
            return null;
        }
    }

    private sealed partial class X11Preview(nint gtkWindow, nint webview, nint display, nuint xid) : IPreviewSurface, IPreviewScript
    {
        private const string Gtk = "libgtk-3.so.0", Gdk = "libgdk-3.so.0", WebKit = "libwebkit2gtk-4.1.so.0", Xlib = "libX11.so.6";
        [DllImport(Gtk)] private static extern int gtk_init_check(nint argc, nint argv);
        [DllImport(Gdk)] private static extern void gdk_set_allowed_backends([MarshalAs(UnmanagedType.LPUTF8Str)] string backends);
        [DllImport(Gtk)] private static extern nint gtk_window_new(int type);
        [DllImport(Gtk)] private static extern void gtk_container_add(nint container, nint widget);
        [DllImport(Gtk)] private static extern void gtk_widget_realize(nint widget);
        [DllImport(Gtk)] private static extern void gtk_widget_show_all(nint widget);
        [DllImport(Gtk)] private static extern nint gtk_widget_get_window(nint widget);
        [DllImport(Gtk)] private static extern void gtk_widget_destroy(nint widget);
        [DllImport(Gtk)] private static extern void gtk_window_resize(nint window, int width, int height);
        [DllImport(Gtk)] private static extern int gtk_widget_get_scale_factor(nint widget);
        [DllImport("libglib-2.0.so.0")] private static extern int g_main_context_iteration(nint context, int block);
        [DllImport(Gdk)] private static extern nint gdk_window_get_display(nint window);
        [DllImport(Gdk)] private static extern nint gdk_x11_display_get_xdisplay(nint display);
        [DllImport(Gdk)] private static extern nuint gdk_x11_window_get_xid(nint window);
        [DllImport(Xlib)] private static extern int XReparentWindow(nint d, nuint child, nuint parent, int x, int y);
        [DllImport(Xlib)] private static extern int XMoveResizeWindow(nint d, nuint w, int x, int y, uint width, uint height);
        [DllImport(Xlib)] private static extern int XFlush(nint d);
        [DllImport(WebKit)] private static extern nint webkit_web_view_new();
        [DllImport(WebKit)] private static extern void webkit_web_view_load_uri(nint view, [MarshalAs(UnmanagedType.LPUTF8Str)] string url);
        [DllImport(WebKit)] private static extern nint webkit_web_view_get_uri(nint view);
        [DllImport(WebKit)] private static extern void webkit_web_view_go_back(nint view);
        [DllImport(WebKit)] private static extern void webkit_web_view_go_forward(nint view);
        [DllImport(WebKit)] private static extern void webkit_web_view_reload(nint view);
        [DllImport(WebKit)] private static extern void webkit_web_view_stop_loading(nint view);
        private bool shown;

        public static X11Preview? Open(nint parent)
        {
            if (!NativeLibrary.TryLoad(WebKit, out var library))
                return null;
            NativeLibrary.Free(library);
            gdk_set_allowed_backends("x11");
            if (gtk_init_check(0, 0) == 0)
                return null;
            var child = gtk_window_new(1);
            var view = webkit_web_view_new();
            if (view == 0)
            {
                gtk_widget_destroy(child);
                return null;
            }
            gtk_container_add(child, view);
            gtk_widget_realize(child);
            nint window = gtk_widget_get_window(child);
            nuint xid = gdk_x11_window_get_xid(window);
            nint display = gdk_x11_display_get_xdisplay(gdk_window_get_display(window));
            if (display == 0 || xid == 0)
            {
                gtk_widget_destroy(child);
                return null;
            }
            XReparentWindow(display, xid, (nuint)parent, 0, 0);
            return new(child, view, display, xid);
        }

        public void Move(Rect rect, float scale, float windowHeight)
        {
            int width = Math.Max(1, (int)MathF.Round(rect.Width * scale)), height = Math.Max(1, (int)MathF.Round(rect.Height * scale));
            int gtkScale = Math.Max(1, gtk_widget_get_scale_factor(gtkWindow));
            gtk_window_resize(gtkWindow, Math.Max(1, width / gtkScale), Math.Max(1, height / gtkScale));
            if (!shown)
            {
                gtk_widget_show_all(gtkWindow);
                shown = true;
            }
            XMoveResizeWindow(display, xid, (int)MathF.Round(rect.X * scale), (int)MathF.Round(rect.Y * scale), (uint)width, (uint)height);
            XFlush(display);
        }
        public void Pump()
        {
            for (int i = 0; i < 24 && g_main_context_iteration(0, 0) != 0; i++) { }
        }
        public void Navigate(string address) => webkit_web_view_load_uri(webview, address);
        public string? Address => Marshal.PtrToStringUTF8(webkit_web_view_get_uri(webview));
        public void Back() => webkit_web_view_go_back(webview);
        public void Forward() => webkit_web_view_go_forward(webview);
        public void Reload() => webkit_web_view_reload(webview);
        public void Stop() => webkit_web_view_stop_loading(webview);
        public void Dispose() => gtk_widget_destroy(gtkWindow);
    }

    private sealed partial class ApplePreview(nint view, bool flipped, nint framework) : IPreviewSurface, IPreviewScript
    {
        private const string ObjC = "/usr/lib/libobjc.A.dylib";
        [StructLayout(LayoutKind.Sequential)]
        private readonly record struct NativeRect(double X, double Y, double Width, double Height);

        [DllImport(ObjC)] private static extern nint objc_getClass([MarshalAs(UnmanagedType.LPUTF8Str)] string name);
        [DllImport(ObjC)] private static extern nint sel_registerName([MarshalAs(UnmanagedType.LPUTF8Str)] string name);
        [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern nint Msg(nint obj, nint sel);
        [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern nint MsgArg(nint obj, nint sel, nint arg);
        [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern nint MsgUtf8(nint obj, nint sel, [MarshalAs(UnmanagedType.LPUTF8Str)] string arg);
        [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern nint MsgInit(nint obj, nint sel, NativeRect rect, nint config);
        [DllImport(ObjC, EntryPoint = "objc_msgSend")] private static extern void MsgRect(nint obj, nint sel, NativeRect rect);
        private static nint Send(nint obj, string name) => Msg(obj, sel_registerName(name));
        private static nint Send(nint obj, string name, nint arg) => MsgArg(obj, sel_registerName(name), arg);

        public static ApplePreview? Open(nint window)
        {
            if (!NativeLibrary.TryLoad("/System/Library/Frameworks/WebKit.framework/WebKit", out var library))
                return null;
            var holder = OperatingSystem.IsIOS() ? Send(Send(window, "rootViewController"), "view") : Send(window, "contentView");
            var type = objc_getClass("WKWebView");
            if (holder == 0 || type == 0)
            {
                NativeLibrary.Free(library);
                return null;
            }
            var config = Send(objc_getClass("WKWebViewConfiguration"), "new");
            var webview = MsgInit(Send(type, "alloc"), sel_registerName("initWithFrame:configuration:"), default, config);
            Send(config, "release");
            if (webview == 0)
            {
                NativeLibrary.Free(library);
                return null;
            }
            Send(holder, "addSubview:", webview);
            return new(webview, OperatingSystem.IsIOS() || (Send(holder, "isFlipped") & 0xff) != 0, library);
        }
        public void Move(Rect rect, float scale, float windowHeight) =>
            MsgRect(view, sel_registerName("setFrame:"), new(rect.X, flipped ? rect.Y : windowHeight - rect.Y - rect.Height, rect.Width, rect.Height));
        public void Navigate(string address)
        {
            var str = MsgUtf8(objc_getClass("NSString"), sel_registerName("stringWithUTF8String:"), address);
            var url = Send(objc_getClass("NSURL"), "URLWithString:", str);
            if (url != 0)
                Send(view, "loadRequest:", Send(objc_getClass("NSURLRequest"), "requestWithURL:", url));
        }
        public string? Address => Marshal.PtrToStringUTF8(Send(Send(Send(view, "URL"), "absoluteString"), "UTF8String"));
        public void Back() => Send(view, "goBack");
        public void Forward() => Send(view, "goForward");
        public void Reload() => Send(view, "reload");
        public void Stop() => Send(view, "stopLoading");
        public void Dispose()
        {
            Send(view, "removeFromSuperview");
            Send(view, "release");
            NativeLibrary.Free(framework);
        }
    }
}

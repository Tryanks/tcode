using System.Runtime.InteropServices;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    internal interface IPreviewSurface : IDisposable
    {
        void Move(Rect rect, float scale, float windowHeight);
        void Navigate(string address);
        void SetVisible(bool visible);
        void Back();
        void Forward();
        void Reload();
        void Stop();
        string? Address { get; }
        void Pump() { }
    }

    private sealed class PreviewViewport(Workspace workspace) : Component
    {
        private WaylandPreviewInput? waylandInput;

        protected override Node Build()
        {
            var window = AppWindow.Current;
            if (OperatingSystem.IsLinux() && DesignWindow.Wayland)
                waylandInput = new WaylandPreviewInput(window);
            var notice = new Signal<string>("");
            if (workspace.IsLocalHost)
                Attach(window, null, null, notice);
            else
                _ = OpenAttached(window, notice);
            var body = Dynamic(() => notice.Value.Length > 0 ? Text(notice.Value).Wrap() : Stack().Grow());
            return waylandInput == null ? body : Stack(body, waylandInput).AlignItems(Align.Stretch);
        }

        private async Task OpenAttached(AppWindow window, Signal<string> notice)
        {
            notice.Value = workspace.L("preview.remote_isolation_unavailable");
            if (OperatingSystem.IsBrowser() || window.NativeHandle == 0 || workspace.connection is not { } client ||
                !workspace.ToolAllowed("preview")) return;
            string slot = Guid.NewGuid().ToString("N");
            var opening = client.OpenPreviewProxyAsync(slot, (url, failure) => window.Post(() =>
            {
                if (workspace.connection == client && workspace.previewSlot == slot && !Unmounted.IsCancellationRequested)
                    workspace.Error = $"{url} · {failure}";
            }));
            Task? closing = null;
            void Close() => closing ??= CloseLease(opening, () => client.ClosePreviewProxyAsync(slot));
            Unmounted.Register(Close);
            notice.Value = workspace.L("preview.starting");
            try
            {
                string origin = await opening;
                if (Unmounted.IsCancellationRequested || workspace.connection != client) { Close(); return; }
                if (!Uri.TryCreate(origin, UriKind.Absolute, out var proxy) || proxy.Scheme != "http" ||
                    proxy.Host != "127.0.0.1" || proxy.Port < 1 || proxy.UserInfo.Length > 0 ||
                    proxy.PathAndQuery != "/" || proxy.Fragment.Length > 0)
                    throw new InvalidOperationException(workspace.L("preview.remote_isolation_unavailable"));
                if (!Attach(window, proxy, slot, notice)) Close();
            }
            catch (Exception ex)
            {
                Close();
                notice.Value = workspace.L("preview.remote_isolation_unavailable");
                workspace.Error = ex.Message;
            }
        }

        private static async Task CloseLease(Task<string> opening, Func<Task> close)
        {
            // Finish outside the Fuju component scope even if the user closes this
            // tab while the authenticated proxy is still being created.
            try { await opening.ConfigureAwait(false); await close().ConfigureAwait(false); }
            catch (Exception) { /* Disconnection also releases native leases. */ }
        }

        private bool Attach(AppWindow window, Uri? proxy, string? slot, Signal<string> notice)
        {
            var surface = TryOpen(window.NativeHandle, proxy, slot, PreviewDocument.Initialize);
            workspace.previewSurface = surface;
            workspace.SetPreviewReady(surface != null);
            if (surface == null)
            {
                notice.Value = workspace.L(proxy == null ? "preview.unavailable_hint" : "preview.remote_isolation_unavailable");
                return false;
            }
            if (surface is GtkPreview { Nested: {} nested } && waylandInput != null)
            {
                waylandInput.Attach(nested);
                InvalidatePaint();
            }
            surface.SetVisible(false);
            workspace.previewSlot = slot;
            workspace.OfferPreview(surface);
            notice.Value = "";
            Unmounted.Register(() =>
            {
                workspace.WithdrawPreview(surface);
                waylandInput?.Detach();
                surface.Dispose();
                if (workspace.previewSurface == surface)
                {
                    workspace.previewSlot = null;
                    workspace.previewNavigation = null;
                    workspace.previewSurface = null;
                    workspace.PreviewReady = false;
                }
            });
            _ = UpdateSurface(surface, window);
            var address = Reactive.Untracked(() => workspace.PreviewAddress);
            if (address.Length > 0) _ = workspace.OpenPreview(address);
            return true;
        }

        private async Task UpdateSurface(IPreviewSurface surface, AppWindow window)
        {
            var timer = new PeriodicTimer(TimeSpan.FromMilliseconds(32));
            Unmounted.Register(timer.Dispose);
            Rect lastBounds = default, lastClip = default;
            float lastScale = 0;
            bool wasVisible = false;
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
                    bool visible = (workspace.paneOwner?.HostIsVisible ?? workspace.HostIsVisible) && bounds.Width > 0 && bounds.Height > 0;
                    Rect clip = bounds;
                    if (WindowHost is {} host)
                    {
                        clip = bounds.Intersect(new Rect(0, 0, window.Size.Width, window.Size.Height));
                        for (Node? parent = Parent; parent != null; parent = parent.Parent)
                            if (parent.ClipsContent) clip = clip.Intersect(parent.BoundsInWindow);
                        visible = visible && IsEffectivelyVisible && host.OverlayRoots.IsEmpty && clip.Width > 0 && clip.Height > 0;
                    }
                    if (wasVisible != visible)
                    {
                        waylandInput?.SetPageVisible(visible);
                        surface.SetVisible(visible);
                        wasVisible = visible;
                        if (waylandInput != null) InvalidatePaint();
                    }
                    if (visible && bounds.Width > 0 && bounds.Height > 0 && (bounds != lastBounds || clip != lastClip || scale != lastScale))
                    {
                        if (surface is GtkPreview { Nested: not null } gtk) gtk.Clip = clip;
                        surface.Move(bounds, scale, window.Size.Height);
                        lastClip = clip;
                        lastBounds = bounds;
                        lastScale = scale;
                        if (waylandInput != null) InvalidatePaint();
                    }
                    surface.Pump();
                    waylandInput?.Poll();
                    workspace.AdvancePreviewLayout();
                    if (surface is IPreviewScript script && Environment.TickCount64 >= nextInputCheck && inputCheck?.IsCompleted != false)
                    {
                        nextInputCheck = Environment.TickCount64 + 700;
                        inputCheck = PollUserInput(script);
                    }
                    var address = surface.Address;
                    if (!string.IsNullOrWhiteSpace(address) && address != lastUrl && address != "about:blank")
                    {
                        lastUrl = address;
                        workspace.PreviewAddress = address;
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

        private static IPreviewSurface? TryOpen(nint parent, Uri? proxy, string? slot, string bootstrap)
        {
            if (parent == 0)
                return null;
            try
            {
#if ANDROID
                if (OperatingSystem.IsAndroid())
                    return AndroidPreview.Open(parent, proxy, slot);
#endif
#if TCODE_WEBVIEW2
                if (OperatingSystem.IsWindows())
                    return WindowsPreview.Open(parent, proxy, bootstrap);
#endif
                if (OperatingSystem.IsMacOS() || OperatingSystem.IsIOS())
                    return ApplePreview.Open(parent, proxy, bootstrap);
                if (OperatingSystem.IsLinux())
                    return GtkPreview.Open(parent, proxy, bootstrap);
            }
            catch (DllNotFoundException) { }
            catch (EntryPointNotFoundException) { }
            return null;
        }
    }

    internal sealed partial class GtkPreview(nint gtkWindow, nint webview, nint display, nuint xid, WaylandPreviewBridge? nested) : IPreviewSurface, IPreviewScript
    {
        internal WaylandPreviewBridge? Nested => nested;
        internal Rect Clip { get; set; }
        private Rect allocation;
        private float deviceScale = 1;
        private bool shown;

        private const string Gtk = "libgtk-3.so.0", Gdk = "libgdk-3.so.0", WebKit = "libwebkit2gtk-4.1.so.0", Xlib = "libX11.so.6";
        [DllImport(Gtk)] private static extern int gtk_init_check(nint argc, nint argv);
        [DllImport(Gdk)] private static extern void gdk_set_allowed_backends([MarshalAs(UnmanagedType.LPUTF8Str)] string backends);
        [DllImport(Gtk)] private static extern nint gtk_window_new(int type);
        [DllImport(Gtk)] private static extern void gtk_window_set_title(nint window, [MarshalAs(UnmanagedType.LPUTF8Str)] string title);
        [DllImport(Gtk)] private static extern void gtk_window_set_decorated(nint window, int decorated);
        [DllImport(Gtk)] private static extern void gtk_container_add(nint container, nint widget);
        [DllImport(Gtk)] private static extern void gtk_widget_realize(nint widget);
        [DllImport(Gtk)] private static extern void gtk_widget_show_all(nint widget);
        [DllImport(Gtk)] private static extern void gtk_widget_hide(nint widget);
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
        [DllImport(WebKit)] private static extern void webkit_settings_set_enable_fullscreen(nint settings, int enabled);
        [DllImport(WebKit)] private static extern void webkit_web_view_load_uri(nint view, [MarshalAs(UnmanagedType.LPUTF8Str)] string url);
        [DllImport(WebKit)] private static extern nint webkit_web_view_get_uri(nint view);
        [DllImport(WebKit)] private static extern void webkit_web_view_go_back(nint view);
        [DllImport(WebKit)] private static extern void webkit_web_view_go_forward(nint view);
        [DllImport(WebKit)] private static extern void webkit_web_view_reload(nint view);
        [DllImport(WebKit)] private static extern void webkit_web_view_stop_loading(nint view);

        public static GtkPreview? Open(nint parent, Uri? proxy, string bootstrap)
        {
            if (!NativeLibrary.TryLoad(WebKit, out var library)) return null;
            NativeLibrary.Free(library);
            WaylandPreviewBridge? bridge = null;
            nint child = 0;
            bool opened = false;
            try
            {
                if (DesignWindow.Wayland)
                {
                    bridge = WaylandPreviewBridge.Open(parent);
                    if (bridge == null) return null;
                }
                else
                {
                    gdk_set_allowed_backends("x11");
                    if (gtk_init_check(0, 0) == 0) return null;
                }
                child = gtk_window_new(bridge == null ? 1 : 0);
                if (child == 0) return null;
                if (bridge != null)
                {
                    gtk_window_set_title(child, "tcode-nest:" + bridge.Id.ToString(System.Globalization.CultureInfo.InvariantCulture));
                    gtk_window_set_decorated(child, 0);
                }

                // Create the request context before realizing the view. A remote slot always uses
                // its own in-memory profile and its session's authenticated loopback proxy.
                var view = proxy == null ? webkit_web_view_new() : CreateIsolatedGtkView(proxy);
                if (view == 0) return null;
                // A video or demo page stays inside the preview, including in a remote slot.
                webkit_settings_set_enable_fullscreen(webkit_web_view_get_settings(view), 0);
                AddDocumentAgent(view, bootstrap);
                gtk_container_add(child, view);
                gtk_widget_realize(child);
                nint display = 0;
                nuint xid = 0;
                if (bridge == null)
                {
                    nint native = gtk_widget_get_window(child);
                    xid = gdk_x11_window_get_xid(native);
                    display = gdk_x11_display_get_xdisplay(gdk_window_get_display(native));
                    if (display == 0 || xid == 0) return null;
                    XReparentWindow(display, xid, (nuint)parent, 0, 0);
                }
                opened = true;
                var surface = new GtkPreview(child, view, display, xid, bridge);
                surface.ObserveNavigation();
                return surface;
            }
            finally
            {
                if (!opened)
                {
                    bridge?.Dispose();
                    if (child != 0) gtk_widget_destroy(child);
                }
            }
        }

        public void Move(Rect rect, float scale, float windowHeight)
        {
            allocation = rect;
            deviceScale = scale;
            int width = Math.Max(1, (int)MathF.Round(rect.Width * scale)), height = Math.Max(1, (int)MathF.Round(rect.Height * scale));
            int gtkScale = Math.Max(1, gtk_widget_get_scale_factor(gtkWindow));
            gtk_window_resize(gtkWindow, Math.Max(1, width / gtkScale), Math.Max(1, height / gtkScale));
            if (nested != null) nested.Place(rect, Clip, scale, shown);
            else
            {
                XMoveResizeWindow(display, xid, (int)MathF.Round(rect.X * scale), (int)MathF.Round(rect.Y * scale), (uint)width, (uint)height);
                XFlush(display);
            }
        }
        public void Pump()
        {
            for (int i = 0; i < 24 && g_main_context_iteration(0, 0) != 0; i++) { }
        }
        public void SetVisible(bool visible)
        {
            shown = visible;
            if (visible) gtk_widget_show_all(gtkWindow);
            else if (nested == null) gtk_widget_hide(gtkWindow);
            nested?.Place(allocation, Clip, deviceScale, visible);
        }
        public void Navigate(string address)
        {
            Failure = null;
            webkit_web_view_load_uri(webview, address);
        }
        public string? Address => Marshal.PtrToStringUTF8(webkit_web_view_get_uri(webview));
        public void Back() => webkit_web_view_go_back(webview);
        public void Forward() => webkit_web_view_go_forward(webview);
        public void Reload() => webkit_web_view_reload(webview);
        public void Stop() => webkit_web_view_stop_loading(webview);
        public void Dispose()
        {
            StopObserving();
            nested?.Dispose();
            gtk_widget_destroy(gtkWindow);
        }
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

        public static ApplePreview? Open(nint window, Uri? proxy, string bootstrap)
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
            var preferences = Send(config, "preferences");
            if ((Send(preferences, "respondsToSelector:", sel_registerName("setElementFullscreenEnabled:")) & 0xff) != 0)
                Send(preferences, "setElementFullscreenEnabled:", 0);
            if (proxy != null && !SetIsolatedAppleProxy(config, proxy))
            {
                Send(config, "release");
                NativeLibrary.Free(library);
                return null;
            }
            AddDocumentAgent(config, bootstrap);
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
        public void SetVisible(bool visible) => Send(view, "setHidden:", visible ? 0 : 1);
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

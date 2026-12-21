using System.Runtime.InteropServices;
using System.Text.Json.Nodes;

namespace Tcode;

public sealed partial class Workspace
{
    internal abstract class LinuxWebKit : IPreviewScript
    {
        protected abstract nint View { get; }
        [DllImport(WebKit)] private static extern int webkit_web_view_is_loading(nint view);
        public bool Loading => webkit_web_view_is_loading(View) != 0;
        public string? Failure { get; protected set; }
        private const string WebKit = "Tcode.LinuxWebKit";
        private const string ScriptEngine = "Tcode.LinuxJavaScriptCore";
        private const string Wpe = "libWPEWebKit-2.0.so.1";

        // The display backend is fixed at process start. WPE and GTK both export
        // the GLib WebKit scripting API, but only one may register the GTypes.
        static LinuxWebKit()
        {
            if (!OperatingSystem.IsLinux()) return;
            NativeLibrary.SetDllImportResolver(typeof(LinuxWebKit).Assembly, (name, _, _) => name switch
            {
                WebKit => NativeLibrary.Load(DesignWindow.Wayland ? Wpe : "libwebkit2gtk-4.1.so.0"),
                ScriptEngine => NativeLibrary.Load(DesignWindow.Wayland ? Wpe : "libjavascriptcoregtk-4.1.so.0"),
                _ => 0
            });
        }

        private const string Glib = "libglib-2.0.so.0", Cairo = "libcairo.so.2";
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate void Ready(nint view, nint result, nint data);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int PngWriter(nint state, nint data, uint length);
        private static readonly Ready Completed = Complete;
        private static readonly PngWriter WritePng = WritePngChunk;

        [DllImport(WebKit)] private static extern void webkit_web_view_call_async_javascript_function(nint view,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string body, nint length, nint arguments,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string? world, nint source, nint cancel, Ready callback, nint state);
        [DllImport(WebKit)] private static extern nint webkit_web_view_call_async_javascript_function_finish(nint view, nint result, out nint error);
        [DllImport(ScriptEngine)] private static extern nint jsc_value_to_json(nint value, uint indent);
        [DllImport(Glib)] private static extern void g_error_free(nint error);
        [DllImport(Glib)] private static extern void g_free(nint value);
        [DllImport("libgobject-2.0.so.0")] protected static extern void g_object_unref(nint value);
        [DllImport(WebKit)] private static extern void webkit_web_view_get_snapshot(nint view, int region, int options, nint cancel, Ready callback, nint state);
        [DllImport(WebKit)] private static extern nint webkit_web_view_get_snapshot_finish(nint view, nint result, out nint error);
        [DllImport(Cairo)] private static extern int cairo_surface_write_to_png_stream(nint surface, PngWriter callback, nint data);
        [DllImport(Cairo)] private static extern int cairo_image_surface_get_width(nint surface);
        [DllImport(Cairo)] private static extern int cairo_image_surface_get_height(nint surface);
        [DllImport(Cairo)] private static extern nint cairo_surface_create_for_rectangle(nint source, double x, double y, double width, double height);
        [DllImport(Cairo)] private static extern void cairo_surface_destroy(nint image);

        [DllImport(Wpe)] private static extern int webkit_image_get_width(nint image);
        [DllImport(Wpe)] private static extern int webkit_image_get_height(nint image);
        [DllImport(Wpe)] private static extern int webkit_image_get_stride(nint image);
        [DllImport(Wpe)] private static extern nint webkit_image_as_bytes(nint image);
        [DllImport(Glib)] private static extern nint g_bytes_get_data(nint bytes, out nuint length);
        [DllImport(Cairo)] private static extern nint cairo_image_surface_create_for_data(nint data, int format, int width, int height, int stride);
        [DllImport(Cairo)] private static extern void cairo_surface_set_device_scale(nint surface, double x, double y);

        private static nint FromWpe(nint image)
        {
            // WPE 2.54 exposes WebKitImage, not GTK 3's cairo_surface_t. The
            // premultiplied BGRA pixels belong to the image for its lifetime.
            int width = webkit_image_get_width(image), height = webkit_image_get_height(image);
            int stride = webkit_image_get_stride(image);
            var data = g_bytes_get_data(webkit_image_as_bytes(image), out var length);
            if (width <= 0 || height <= 0 || stride < 4L * width || data == 0 || (ulong)length < (ulong)stride * (ulong)height)
                throw new InvalidDataException("WPE returned an invalid snapshot.");
            var surface = cairo_image_surface_create_for_data(data, 0, width, height, stride);
            if (surface == 0) throw new IOException("Cannot create the WPE snapshot surface.");
            return surface;
        }

        private static void Complete(nint view, nint result, nint state)
        {
            var handle = GCHandle.FromIntPtr(state);
            try { ((Action<nint, nint>)handle.Target!)(view, result); }
            finally { handle.Free(); }
        }

        private static Task<T> AwaitNative<T>(Action<nint> start, Func<nint, nint, T> finish)
        {
            var completion = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
            void Done(nint view, nint result)
            {
                try { completion.TrySetResult(finish(view, result)); }
                catch (Exception error) { completion.TrySetException(error); }
            }
            var state = GCHandle.Alloc((Action<nint, nint>)Done);
            try { start(GCHandle.ToIntPtr(state)); }
            catch { state.Free(); throw; }
            return completion.Task;
        }

        private static Exception WebKitError(nint error)
        {
            if (error == 0)
                return new InvalidOperationException("WebKit did not return a result");
            var message = Marshal.PtrToStringUTF8(Marshal.ReadIntPtr(error, 8));
            g_error_free(error);
            return new InvalidOperationException(message);
        }

        [DllImport(WebKit)] private static extern nint webkit_web_view_get_user_content_manager(nint view);
        [DllImport(WebKit)] private static extern nint webkit_user_script_new_for_world(
            [MarshalAs(UnmanagedType.LPUTF8Str)] string source, int frames, int time,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string world, nint allow, nint block);
        [DllImport(WebKit)] private static extern nint webkit_user_script_new(
            [MarshalAs(UnmanagedType.LPUTF8Str)] string source, int frames, int time, nint allow, nint block);
        [DllImport(WebKit)] private static extern void webkit_user_content_manager_add_script(nint manager, nint script);
        [DllImport(WebKit)] private static extern void webkit_user_script_unref(nint script);

        protected static void AddDocumentAgent(nint view, string source)
        {
            // Retain the named world through the user content manager. Ref identities and
            // trusted-input listeners then survive separate asynchronous tool invocations.
            var agent = webkit_user_script_new_for_world(source, 1 /* top frame */, 0 /* start */, "tcode", 0, 0);
            if (agent == 0) throw new InvalidOperationException("WebKit could not register the preview agent");
            try { webkit_user_content_manager_add_script(webkit_web_view_get_user_content_manager(view), agent); }
            finally { webkit_user_script_unref(agent); }
            var observer = webkit_user_script_new(PreviewDocument.ConsoleObserver, 1, 0, 0, 0);
            if (observer == 0) return;
            try { webkit_user_content_manager_add_script(webkit_web_view_get_user_content_manager(view), observer); }
            finally { webkit_user_script_unref(observer); }
        }

        public Task<JsonNode?> Script(string body, bool isolated) =>
            AwaitNative(state => webkit_web_view_call_async_javascript_function(View, body, -1, 0, isolated ? "tcode" : null, 0, 0, Completed, state),
                static (view, result) =>
                {
                    var value = webkit_web_view_call_async_javascript_function_finish(view, result, out var error);
                    if (value == 0)
                        throw WebKitError(error);
                    try
                    {
                        var text = jsc_value_to_json(value, 0);
                        if (text == 0)
                            return null;
                        try { return JsonNode.Parse(Marshal.PtrToStringUTF8(text)!); }
                        finally { g_free(text); }
                    }
                    finally { g_object_unref(value); }
                });

        public Task<string> Screenshot(bool fullPage, JsonNode? region) =>
            AwaitNative(state => webkit_web_view_get_snapshot(View, fullPage && region == null ? 1 : 0, 0, 0, Completed, state),
                (view, result) =>
                {
                    var snapshot = webkit_web_view_get_snapshot_finish(view, result, out var error);
                    if (snapshot == 0)
                        throw WebKitError(error);
                    nint image = 0, crop = 0;
                    try
                    {
                        image = DesignWindow.Wayland ? FromWpe(snapshot) : snapshot;
                        if (region != null)
                        {
                            var r = VisibleElement(region);
                            // WebKit can apply fractional zoom while Cairo still
                            // reports a scale of one. Map CSS edges to bitmap pixels.
                            double sx = cairo_image_surface_get_width(image) / (double)region["viewportWidth"]!;
                            double sy = cairo_image_surface_get_height(image) / (double)region["viewportHeight"]!;
                            double left = Math.Round(r.X * sx), top = Math.Round(r.Y * sy);
                            cairo_surface_set_device_scale(image, 1, 1);
                            crop = cairo_surface_create_for_rectangle(image, left, top,
                                Math.Max(1, Math.Round((r.X + r.Width) * sx) - left),
                                Math.Max(1, Math.Round((r.Y + r.Height) * sy) - top));
                        }
                        using var stream = new MemoryStream();
                        var handle = GCHandle.Alloc(stream);
                        try
                        {
                            if (cairo_surface_write_to_png_stream(crop == 0 ? image : crop, WritePng, GCHandle.ToIntPtr(handle)) != 0)
                                throw new IOException("Could not encode the preview screenshot");
                            return Convert.ToBase64String(stream.GetBuffer(), 0, (int)stream.Length);
                        }
                        finally { handle.Free(); }
                    }
                    finally
                    {
                        if (crop != 0) cairo_surface_destroy(crop);
                        if (image != 0) cairo_surface_destroy(image);
                        if (DesignWindow.Wayland) g_object_unref(snapshot);
                    }
                });

        private static unsafe int WritePngChunk(nint state, nint data, uint length)
        {
            try
            {
                var stream = (MemoryStream)GCHandle.FromIntPtr(state).Target!;
                if (stream.Length + length > 11 * 1024 * 1024)
                    return 11;
                stream.Write(new ReadOnlySpan<byte>((void*)data, checked((int)length)));
                return 0;
            }
            catch { return 11; }
        }
    }

    private static (double X, double Y, double Width, double Height) VisibleElement(JsonNode region)
    {
        double x = (double)region["x"]!, y = (double)region["y"]!, width = (double)region["width"]!, height = (double)region["height"]!;
        double right = Math.Min(x + width, (double)region["viewportWidth"]!), bottom = Math.Min(y + height, (double)region["viewportHeight"]!);
        x = Math.Max(0, x); y = Math.Max(0, y);
        if (right <= x || bottom <= y)
            throw new InvalidOperationException("The element has no visible area");
        return (x, y, right - x, bottom - y);
    }
}

using System.Runtime.InteropServices;
using System.Text.Json.Nodes;

namespace Tcode;

public sealed partial class Workspace
{
    internal sealed partial class GtkPreview
    {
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
        [DllImport("libjavascriptcoregtk-4.1.so.0")] private static extern nint jsc_value_to_json(nint value, uint indent);
        [DllImport(Glib)] private static extern void g_error_free(nint error);
        [DllImport(Glib)] private static extern void g_free(nint value);
        [DllImport("libgobject-2.0.so.0")] private static extern void g_object_unref(nint value);
        [DllImport(WebKit)] private static extern void webkit_web_view_get_snapshot(nint view, int region, int options, nint cancel, Ready callback, nint state);
        [DllImport(WebKit)] private static extern nint webkit_web_view_get_snapshot_finish(nint view, nint result, out nint error);
        [DllImport(Cairo)] private static extern int cairo_surface_write_to_png_stream(nint surface, PngWriter callback, nint data);
        [DllImport(Cairo)] private static extern void cairo_surface_get_device_scale(nint surface, out double x, out double y);
        [DllImport(Cairo)] private static extern nint cairo_surface_create_for_rectangle(nint source, double x, double y, double width, double height);
        [DllImport(Cairo)] private static extern void cairo_surface_destroy(nint image);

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

        private static void AddDocumentAgent(nint view, string source)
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
            AwaitNative(state => webkit_web_view_call_async_javascript_function(webview, body, -1, 0, isolated ? "tcode" : null, 0, 0, Completed, state),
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
            AwaitNative(state => webkit_web_view_get_snapshot(webview, fullPage && region == null ? 1 : 0, 0, 0, Completed, state),
                (view, result) =>
                {
                    var image = webkit_web_view_get_snapshot_finish(view, result, out var error);
                    if (image == 0)
                        throw WebKitError(error);
                    nint crop = 0;
                    try
                    {
                        if (region != null)
                        {
                            var r = VisibleElement(region);
                            // Cairo rounds the two edges of a fractional subsurface
                            // inward. Align its origin and size to device pixels first.
                            cairo_surface_get_device_scale(image, out double sx, out double sy);
                            crop = cairo_surface_create_for_rectangle(image,
                                Math.Round(r.X * sx) / sx, Math.Round(r.Y * sy) / sy,
                                Math.Max(1, Math.Round(r.Width * sx)) / sx,
                                Math.Max(1, Math.Round(r.Height * sy)) / sy);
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
                        cairo_surface_destroy(image);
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

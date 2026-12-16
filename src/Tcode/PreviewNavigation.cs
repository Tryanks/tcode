using System.Runtime.InteropServices;

namespace Tcode;

public sealed partial class Workspace
{
    internal sealed partial class GtkPreview
    {
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int Failed(nint view, int stage, nint address, nint error, nint data);

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate void Changed(nint view, int stage, nint data);

        [DllImport("libgobject-2.0.so.0")]
        private static extern nuint g_signal_connect_data(nint view,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string name, nint callback, nint state, nint notify, int flags);

        [DllImport("libgobject-2.0.so.0")]
        private static extern void g_signal_handler_disconnect(nint view, nuint id);

        private Failed? failed;
        private Changed? changed;
        private nuint changedId, failedId;
        private bool startingErrorDocument;

        private void ObserveNavigation()
        {
            changed = (_, stage, _) =>
            {
                if (stage != 0) return;
                if (!startingErrorDocument) Failure = null;
                startingErrorDocument = false;
            };
            failed = (_, _, _, error, _) =>
            {
                // WebKit reports a cancelled load while switching URLs.
                if (error != 0 && Marshal.ReadInt32(error, 4) is not (302 or 102))
                {
                    Failure = Marshal.PtrToStringUTF8(Marshal.ReadIntPtr(error, 8));
                    startingErrorDocument = true;
                }
                return 0;
            };
            failedId = g_signal_connect_data(webview, "load-failed", Marshal.GetFunctionPointerForDelegate(failed), 0, 0, 0);
            changedId = g_signal_connect_data(webview, "load-changed", Marshal.GetFunctionPointerForDelegate(changed), 0, 0, 0);
        }

        private void StopObserving()
        {
            if (failedId != 0) g_signal_handler_disconnect(webview, failedId);
            if (changedId != 0) g_signal_handler_disconnect(webview, changedId);
            failedId = changedId = 0;
            GC.KeepAlive(failed);
            GC.KeepAlive(changed);
        }
    }
}

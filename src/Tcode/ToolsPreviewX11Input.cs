#if TCODE_DESKTOP
using System.Runtime.InteropServices;

namespace Tcode;

public sealed partial class Workspace
{
    internal sealed partial class GtkPreview
    {
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int Pressed(nint view, nint evt, nint data);

        [DllImport(Gtk)] private static extern void gtk_widget_grab_focus(nint view);
        [DllImport(Gdk)] private static extern uint gdk_event_get_time(nint evt);
        [DllImport(Xlib)] private static extern int XGetInputFocus(nint display, out nuint window, out int revert);
        [DllImport(Xlib)] private static extern int XSetInputFocus(nint display, nuint window, int revert, nuint time);

        private const int RevertToParent = 2;
        private WindowFrames? owner;
        private nuint ownerWindow;
        private nuint pressedId;
        private Pressed? pressed;

        internal void ConnectInput(WindowFrames frames, nint parent)
        {
            ownerWindow = (nuint)parent;
            owner = frames;
            owner.ClientPressed += ReturnInput;
            pressed = (_, evt, _) =>
            {
                XGetInputFocus(display, out var focused, out _);
                if (focused == ownerWindow)
                {
                    gtk_widget_grab_focus(webview);
                    XSetInputFocus(display, xid, RevertToParent, gdk_event_get_time(evt));
                    XFlush(display);
                }
                return 0;
            };
            pressedId = g_signal_connect_data(webview, "button-press-event", Marshal.GetFunctionPointerForDelegate(pressed), 0, 0, 0);
        }

        private void ReturnInput()
        {
            XGetInputFocus(display, out var focused, out _);
            if (focused != xid) return;
            XSetInputFocus(display, ownerWindow, RevertToParent, 0);
            XFlush(display);
        }

        private void DisconnectInput()
        {
            if (owner != null) owner.ClientPressed -= ReturnInput;
            if (pressedId != 0) g_signal_handler_disconnect(webview, pressedId);
            GC.KeepAlive(pressed);
        }
    }
}
#endif

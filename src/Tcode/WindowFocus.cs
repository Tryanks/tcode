using System.Runtime.InteropServices;
using Fuju;

namespace Tcode;

internal sealed partial class WindowFocus(bool initiallyFocused) : WindowExtension
{
    internal Signal<bool> Focused { get; } = new(initiallyFocused);

    public override void OnFocusChanged(bool focused)
    {
        Focused.Value = focused;
#if TCODE_DESKTOP
        if (!focused || urgent == 0) return;
        SetUrgency(urgent, false);
        urgent = 0;
#endif
    }

    internal void RequestAttention(AppWindow window)
    {
#if TCODE_DESKTOP
        nint handle = window.NativeHandle;
        if (handle == 0 || Focused.Peek()) return;
        if (OperatingSystem.IsWindows())
        {
            var info = new FlashInfo
            {
                Size = (uint)Marshal.SizeOf<FlashInfo>(), Handle = handle,
                Flags = FlashTray | FlashUntilForeground
            };
            FlashWindowEx(ref info);
        }
        else if (OperatingSystem.IsMacOS())
        {
            var app = SharedApplication(Class("NSApplication"), Selector("sharedApplication"));
            RequestUserAttention(app, Selector("requestUserAttention:"), InformationalRequest);
        }
        else if (OperatingSystem.IsLinux())
        {
            if (DesignWindow.Wayland)
            {
                if (window.IsVisible) window.Activate();
            }
            else if (urgent == 0 && SetUrgency(handle, true)) urgent = handle;
        }
#endif
    }

#if TCODE_DESKTOP
    private const uint FlashTray = 2, FlashUntilForeground = 12;

    [StructLayout(LayoutKind.Sequential)]
    private struct FlashInfo
    {
        public uint Size;
        public nint Handle;
        public uint Flags, Count, Timeout;
    }

    [LibraryImport("user32.dll")]
    private static partial int FlashWindowEx(ref FlashInfo info);

    private const string ObjC = "/usr/lib/libobjc.A.dylib";
    private const int InformationalRequest = 10;

    [LibraryImport(ObjC, EntryPoint = "objc_getClass", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint Class(string name);
    [LibraryImport(ObjC, EntryPoint = "sel_registerName", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint Selector(string name);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial nint SharedApplication(nint type, nint selector);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial nint RequestUserAttention(nint app, nint selector, nint type);

    private const string Xlib = "libX11.so.6";
    private const int UrgencyHint = 1 << 8;
    private nint urgent;

    [LibraryImport(Xlib)] private static partial nint XOpenDisplay(nint name);
    [LibraryImport(Xlib)] private static partial int XCloseDisplay(nint display);
    [LibraryImport(Xlib)] private static partial nint XAllocWMHints();
    [LibraryImport(Xlib)] private static partial nint XGetWMHints(nint display, nint window);
    [LibraryImport(Xlib)] private static partial int XSetWMHints(nint display, nint window, nint hints);
    [LibraryImport(Xlib)] private static partial int XFree(nint data);

    private static bool SetUrgency(nint window, bool enabled)
    {
        var display = XOpenDisplay(0);
        if (display == 0) return false;
        var hints = XGetWMHints(display, window);
        try
        {
            if (enabled && hints == 0) hints = XAllocWMHints();
            if (hints == 0) return false;
            var flags = Marshal.ReadIntPtr(hints);
            if (((flags & UrgencyHint) != 0) == enabled) return false;
            Marshal.WriteIntPtr(hints, enabled ? flags | UrgencyHint : flags & ~UrgencyHint);
            return XSetWMHints(display, window, hints) != 0;
        }
        finally
        {
            if (hints != 0) XFree(hints);
            XCloseDisplay(display);
        }
    }
#endif
}

#if TCODE_MACOS
using System.Runtime.InteropServices;
using Fuju;

namespace Tcode;

internal static partial class DesignMacWindow
{
    private const string ObjC = "/usr/lib/libobjc.A.dylib";
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct NativeRect(double X, double Y, double Width, double Height);

    [LibraryImport(ObjC, EntryPoint = "sel_registerName", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint Selector(string name);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial nint Button(nint window, nint selector, nuint kind);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial NativeRect Bounds(nint view, nint selector);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend_stret")]
    private static partial void BoundsIntel(out NativeRect result, nint view, nint selector);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial NativeRect Convert(nint view, nint selector, NativeRect rect, nint toView);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend_stret")]
    private static partial void ConvertIntel(out NativeRect result, nint view, nint selector, NativeRect rect, nint toView);

    internal static void PositionTrafficLights()
    {
        var window = AppWindow.Current;
        if (window.NativeHandle == 0 || !window.SystemDrawsWindowButtons) return;
        var close = Button(window.NativeHandle, Selector("standardWindowButton:"), 0);
        if (close == 0) return;
        var bounds = Selector("bounds");
        var convert = Selector("convertRect:toView:");
        // GPUI specifies the top and leading margin of the close button. Fuju's offset is relative to AppKit's placement.
        NativeRect button;
        if (RuntimeInformation.ProcessArchitecture == Architecture.X64)
        {
            BoundsIntel(out var rect, close, bounds);
            ConvertIntel(out button, close, convert, rect, 0);
        }
        else button = Convert(close, convert, Bounds(close, bounds), 0);
        if (button.Width <= 0 || button.Height <= 0) return;
        double edge = Math.Min(button.X, window.Size.Width - button.X - button.Width);
        double top = window.Size.Height - button.Y - button.Height;
        window.WindowButtonsOffset = new Point((float)(12 - edge), (float)(19 - top));
    }
}
#endif

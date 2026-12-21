using System.Runtime.InteropServices;

namespace Tcode.Host.Computer;

internal sealed unsafe partial class MacDesktop
{
    private const string SystemLibrary = "/usr/lib/libSystem.B.dylib";

    [LibraryImport(SystemLibrary)] private static partial void dispatch_async_f(nint queue, nint context,
        delegate* unmanaged<nint, void> callback);
    [LibraryImport(Graphics)] private static partial uint CGMainDisplayID();
    [LibraryImport(Graphics)] private static partial Rectangle CGDisplayBounds(uint display);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")] private static partial nint Panel(nint instance, nint message,
        Rectangle frame, nuint style, nuint backing, byte defer);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")] private static partial void Position(nint instance, nint message, Point value);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")] private static partial void Scalar(nint instance, nint message, double value);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")] private static partial void Boolean(nint instance, nint message, byte value);

    private sealed class Cursor
    {
        private static readonly nint queue = NativeLibrary.GetExport(NativeLibrary.Load(SystemLibrary), "_dispatch_main_q");
        private nint panel;

        [UnmanagedCallersOnly]
        private static void Render(nint data)
        {
            var work = GCHandle.FromIntPtr(data);
            try { ((Action)work.Target!)(); }
            catch (Exception error) { Console.Error.WriteLine($"Could not draw the computer use cursor. {error.Message}"); }
            finally { work.Free(); }
        }

        private static void Dispatch(Action paint)
        {
            var work = GCHandle.Alloc(paint);
            try { dispatch_async_f(queue, GCHandle.ToIntPtr(work), &Render); }
            catch { work.Free(); throw; }
        }

        private void Create()
        {
            var instance = Send(objc_getClass("NSPanel"), sel_registerName("alloc"));
            if (instance == 0) return;
            panel = Panel(instance, sel_registerName("initWithContentRect:styleMask:backing:defer:"),
                new Rectangle(0, 0, 20, 20), 128, 2, 0);
            if (panel == 0) return;
            Boolean(panel, sel_registerName("setReleasedWhenClosed:"), 0);
            Boolean(panel, sel_registerName("setOpaque:"), 0);
            Boolean(panel, sel_registerName("setHasShadow:"), 0);
            Boolean(panel, sel_registerName("setIgnoresMouseEvents:"), 1);
            Boolean(panel, sel_registerName("setHidesOnDeactivate:"), 0);
            SendInteger(panel, sel_registerName("setLevel:"), 100);
            SendInteger(panel, sel_registerName("setCollectionBehavior:"), 1 | 256);
            var colors = objc_getClass("NSColor");
            SendInteger(panel, sel_registerName("setBackgroundColor:"), Send(colors, sel_registerName("clearColor")));
            var view = Send(panel, sel_registerName("contentView"));
            Boolean(view, sel_registerName("setWantsLayer:"), 1);
            var layer = Send(view, sel_registerName("layer"));
            var blue = Send(Send(colors, sel_registerName("systemBlueColor")), sel_registerName("CGColor"));
            var white = Send(Send(colors, sel_registerName("whiteColor")), sel_registerName("CGColor"));
            SendInteger(layer, sel_registerName("setBackgroundColor:"), blue);
            SendInteger(layer, sel_registerName("setBorderColor:"), white);
            Scalar(layer, sel_registerName("setCornerRadius:"), 10);
            Scalar(layer, sel_registerName("setBorderWidth:"), 2);
        }

        public void Move(ScreenPoint point, CancellationToken cancel) => Dispatch(() =>
        {
            if (cancel.IsCancellationRequested) return;
            if (panel == 0) Create();
            if (panel == 0) return;
            var height = CGDisplayBounds(CGMainDisplayID()).H;
            Position(panel, sel_registerName("setFrameOrigin:"), new(point.X - 10, height - point.Y - 10));
            Send(panel, sel_registerName("orderFrontRegardless"));
        });

        public void Close() => Dispatch(() =>
        {
            if (panel == 0) return;
            SendInteger(panel, sel_registerName("orderOut:"), 0);
            Send(panel, sel_registerName("close"));
            Send(panel, sel_registerName("release"));
            panel = 0;
        });
    }

    public void Feedback(WindowRoot root, ScreenPoint? from, ScreenPoint to, bool immediate, CancellationToken cancel)
    {
        Verify(root);
        var marker = new Cursor();
        try
        {
            foreach (var point in DesktopPixels.Motion(from, to, immediate))
            {
                cancel.ThrowIfCancellationRequested();
                marker.Move(point, cancel);
                if (cancel.WaitHandle.WaitOne(immediate ? 15 : point == to ? 90 : 12)) cancel.ThrowIfCancellationRequested();
            }
        }
        finally { marker.Close(); }
    }
}

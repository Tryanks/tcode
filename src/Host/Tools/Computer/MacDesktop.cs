using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;
using Meziantou.Framework.Imaging;
using Meziantou.Framework.Imaging.Formats;

namespace Tcode.Host.Computer;

internal sealed unsafe partial class MacDesktop : IDesktopSurface
{
    private const string Foundation = "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation";
    private const string Graphics = "/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics";
    private const string Accessibility = "/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices";
    private const string ObjC = "/usr/lib/libobjc.A.dylib";

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Range(nint Location, nint Length);

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Point(double X, double Y);

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Rectangle(double X, double Y, double W, double H);

    [LibraryImport(Foundation)] private static partial void CFRelease(nint pointer);
    [LibraryImport(Foundation)] private static partial nint CFRetain(nint pointer);
    [LibraryImport(Foundation)] private static partial nuint CFGetTypeID(nint pointer);
    [LibraryImport(Foundation)] private static partial nuint CFStringGetTypeID();
    [LibraryImport(Foundation)] private static partial nuint CFArrayGetTypeID();
    [LibraryImport(Foundation)] private static partial nuint CFNumberGetTypeID();
    [LibraryImport(Foundation)] private static partial nuint CFBooleanGetTypeID();
    [LibraryImport(Foundation)] private static partial byte CFBooleanGetValue(nint value);
    [LibraryImport(Foundation)] private static partial byte CFNumberGetValue(nint value, nint type, out double result);
    [LibraryImport(Foundation)] private static partial nint CFStringGetLength(nint text);
    [LibraryImport(Foundation)] private static partial void CFStringGetCharacters(nint text, Range range, char* buffer);
    [LibraryImport(Foundation)] private static partial nint CFStringCreateWithCharacters(nint allocator, char* characters, nint length);
    [LibraryImport(Foundation)] private static partial nint CFArrayGetCount(nint items);
    [LibraryImport(Foundation)] private static partial nint CFArrayGetValueAtIndex(nint items, nint index);
    [LibraryImport(Foundation)] private static partial nint CFDictionaryGetValue(nint dictionary, nint key);
    [LibraryImport(Foundation)] private static partial byte CFEqual(nint first, nint second);
    [LibraryImport(Graphics)] private static partial nint CGWindowListCopyWindowInfo(uint flags, uint relativeToWindow);
    [LibraryImport(Graphics)] private static partial byte CGRectMakeWithDictionaryRepresentation(nint bounds, out Rectangle result);
    [LibraryImport(ObjC, StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint objc_getClass(string name);
    [LibraryImport(ObjC, StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint sel_registerName(string name);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")] private static partial nint Send(nint instance, nint selector);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")] private static partial nint SendInteger(nint instance, nint selector, nint arg);

    private static class Constants
    {
        private static readonly nint graphics = NativeLibrary.Load(Graphics);
        private static readonly nint foundation = NativeLibrary.Load(Foundation);
        public static readonly nint WindowLayer = GraphicsValue("kCGWindowLayer");
        public static readonly nint WindowNumber = GraphicsValue("kCGWindowNumber");
        public static readonly nint OwnerPid = GraphicsValue("kCGWindowOwnerPID");
        public static readonly nint WindowName = GraphicsValue("kCGWindowName");
        public static readonly nint OwnerName = GraphicsValue("kCGWindowOwnerName");
        public static readonly nint WindowBounds = GraphicsValue("kCGWindowBounds");
        public static readonly nint True = Marshal.ReadIntPtr(NativeLibrary.GetExport(foundation, "kCFBooleanTrue"));
        private static nint GraphicsValue(string name) => Marshal.ReadIntPtr(NativeLibrary.GetExport(graphics, name));
    }

    private readonly record struct Owned(nint Handle) : IDisposable
    {
        public void Dispose() { if (Handle != 0) CFRelease(Handle); }
    }

    private static Owned NativeText(string text)
    {
        fixed (char* chars = text) return new(CFStringCreateWithCharacters(0, chars, text.Length));
    }

    private static string Value(nint pointer)
    {
        if (pointer == 0) return "";
        var kind = CFGetTypeID(pointer);
        if (kind == CFBooleanGetTypeID()) return CFBooleanGetValue(pointer) != 0 ? "true" : "false";
        if (kind == CFNumberGetTypeID() && CFNumberGetValue(pointer, 13, out var number) != 0)
            return number.ToString(CultureInfo.InvariantCulture);
        if (kind != CFStringGetTypeID()) return "";
        int length = (int)Math.Min((long)CFStringGetLength(pointer), 1_048_576L);
        return length <= 0 ? "" : string.Create(length, pointer, (span, data) =>
        {
            fixed (char* destination = span) CFStringGetCharacters(data, new Range(0, span.Length), destination);
        });
    }

    private static int Count(nint array) => array != 0 && CFGetTypeID(array) == CFArrayGetTypeID()
        ? (int)Math.Min((long)CFArrayGetCount(array), int.MaxValue) : 0;

    private static long Number(nint dictionary, nint key)
    {
        nint value = CFDictionaryGetValue(dictionary, key);
        return value != 0 && CFGetTypeID(value) == CFNumberGetTypeID() &&
            CFNumberGetValue(value, 13, out var result) != 0 ? (long)result : -1;
    }

    private static string Bundle(int pid)
    {
        var pool = Send(objc_getClass("NSAutoreleasePool"), sel_registerName("new"));
        try
        {
            var app = SendInteger(objc_getClass("NSRunningApplication"),
                sel_registerName("runningApplicationWithProcessIdentifier:"), pid);
            return Value(Send(app, sel_registerName("bundleIdentifier")));
        }
        finally { if (pool != 0) Send(pool, sel_registerName("drain")); }
    }

    private static Bounds Frame(nint dictionary)
    {
        var data = CFDictionaryGetValue(dictionary, Constants.WindowBounds);
        return data != 0 && CGRectMakeWithDictionaryRepresentation(data, out var box) != 0
            ? new Bounds(box.X, box.Y, box.W, box.H) : default;
    }

    public IReadOnlyList<WindowRoot> Windows(CancellationToken cancel, int? processId = null)
    {
        using var items = new Owned(CGWindowListCopyWindowInfo(1 | 16, 0));
        if (items.Handle == 0) throw new ProtocolException("observation_failed", "Core Graphics returned no windows.");
        var list = new List<WindowRoot>();
        var bundles = new Dictionary<int, string>();
        bool semantic = AXIsProcessTrusted() != 0;
        int count = Count(items.Handle);
        for (int i = 0; i < count; i++)
        {
            cancel.ThrowIfCancellationRequested();
            var item = CFArrayGetValueAtIndex(items.Handle, i);
            if (item == 0 || Number(item, Constants.WindowLayer) != 0) continue;
            int pid = (int)Number(item, Constants.OwnerPid);
            long id = Number(item, Constants.WindowNumber);
            if (id <= 0 || pid <= 0 || pid == Environment.ProcessId || processId != null && processId != pid) continue;
            var frame = Frame(item);
            if (!frame.HasArea) continue;
            if (!bundles.TryGetValue(pid, out var bundle)) bundles[pid] = bundle = Bundle(pid);
            string app = Value(CFDictionaryGetValue(item, Constants.OwnerName));
            string title = Value(CFDictionaryGetValue(item, Constants.WindowName));
            var root = new WindowRoot(pid, (nint)id, "window", app, bundle, title, frame);
            if (semantic)
            {
                using var window = Window(root, false);
                if (window.Handle != 0)
                {
                    var role = Field(window.Handle, "AXRole") + Field(window.Handle, "AXSubrole");
                    string kind = new[] { "sheet", "dialog", "popover", "menu" }.FirstOrDefault(k =>
                        role.Contains(k, StringComparison.OrdinalIgnoreCase)) ?? root.Kind;
                    root = root with { Kind = kind, Title = title.Length > 0 ? title : Field(window.Handle, "AXTitle") };
                }
            }
            list.Add(root);
        }
        return list;
    }

    private static void Verify(WindowRoot root)
    {
        if (root.Pid == Environment.ProcessId || root.Window == 0) throw DesktopInput.Stale();
        using var items = new Owned(CGWindowListCopyWindowInfo(8, (uint)root.Window));
        if (Count(items.Handle) == 0) throw DesktopInput.Stale();
        var item = CFArrayGetValueAtIndex(items.Handle, 0);
        if (Number(item, Constants.OwnerPid) != root.Pid || Number(item, Constants.WindowNumber) != root.Window ||
            Frame(item) != root.Frame) throw DesktopInput.Stale();
    }

    public byte[] Capture(WindowRoot root)
    {
        Verify(root);
        var directory = Directory.CreateTempSubdirectory("tcode-window-");
        var path = Path.Join(directory.FullName, "capture.png");
        try
        {
            var process = new ProcessStartInfo("/usr/sbin/screencapture")
            {
                UseShellExecute = false, CreateNoWindow = true,
                ArgumentList = { "-x", "-l", root.Window.ToString(CultureInfo.InvariantCulture), "-t", "png", path }
            };
            using var capture = Process.Start(process) ?? throw new ProtocolException("capture_failed", "Cannot start screencapture.");
            if (!capture.WaitForExit(15000))
            {
                capture.Kill();
                capture.WaitForExit();
                throw new ProtocolException("capture_failed", "Window capture timed out.");
            }
            if (capture.ExitCode != 0 || !File.Exists(path))
                throw new ProtocolException("capture_failed", "Screen Recording access is missing or needs a Tcode restart.");
            Verify(root);
            using var image = Image.Load<Rgba32>(File.ReadAllBytes(path));
            int w = image.Width, h = image.Height;
            DesktopPixels.Validate(w, h);
            double ratio = Math.Min(1568d / Math.Max(w, h), Math.Sqrt(629145d / ((double)w * h)));
            if (ratio < 1) image.Resize(new ResizeOptions(Math.Max(1, (int)Math.Round(w * ratio)),
                Math.Max(1, (int)Math.Round(h * ratio))) { Mode = ResizeMode.Stretch });
            using var output = new MemoryStream();
            image.Frames[0].Save(output, new JpegEncoder { Quality = 80, MetadataHandling = MetadataHandling.Strip });
            return output.ToArray();
        }
        finally
        {
            File.Delete(path);
            directory.Delete();
        }
    }
}

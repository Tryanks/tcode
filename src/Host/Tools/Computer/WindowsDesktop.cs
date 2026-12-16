using System.Diagnostics;
using System.Runtime.InteropServices;

namespace Tcode.Host.Computer;

internal sealed unsafe partial class WindowsDesktop : IDesktopSurface
{
    private const string User = "user32.dll", Gdi = "gdi32.dll";

    internal static string CompleteEditValue(nint root, nint window, string prefix)
    {
        const int style = -16, password = 0x20;
        const uint getText = 0x000D, textLength = 0x000E, passwordCharacter = 0x00D2, abortIfHung = 2;
        if (window == 0 || IsChild(root, window) == 0 || GetWindowThreadProcessId(root, out int pid) == 0 ||
            GetWindowThreadProcessId(window, out int owner) == 0 || owner != pid) return prefix;
        char* name = stackalloc char[32];
        if (GetClassNameW(window, name, 32) != 4 || !new ReadOnlySpan<char>(name, 4).Equals("Edit", StringComparison.OrdinalIgnoreCase))
            return prefix;
        if ((GetWindowLongW(window, style) & password) != 0 ||
            SendMessageTimeoutW(window, passwordCharacter, 0, 0, abortIfHung, 250, out var mask) == 0 || mask != 0 ||
            SendMessageTimeoutW(window, textLength, 0, 0, abortIfHung, 250, out var length) == 0 ||
            length <= (nuint)prefix.Length || length > 1_048_576) return prefix;
        var buffer = new char[(int)length + 1];
        fixed (char* output = buffer)
        {
            if (SendMessageTimeoutW(window, getText, length + 1, (nint)output, abortIfHung, 250, out var read) == 0 ||
                read > length || read <= (nuint)prefix.Length) return prefix;
            var text = buffer.AsSpan(0, (int)read);
            return text.StartsWith(prefix.AsSpan()) ? text.ToString() : prefix;
        }
    }

    [LibraryImport(User)] private static partial nint GetTopWindow(nint parent);
    [LibraryImport(User)] private static partial nint GetWindow(nint window, uint command);
    [LibraryImport(User)] private static partial int IsWindowVisible(nint window);
    [LibraryImport(User)] private static partial int IsIconic(nint window);
    [LibraryImport(User)] private static partial int GetWindowRect(nint window, out WindowRect rect);
    [LibraryImport(User)] private static partial uint GetWindowThreadProcessId(nint window, out int pid);
    [LibraryImport(User)] private static partial int GetClassNameW(nint window, char* result, int size);
    [LibraryImport(User)] private static partial int GetWindowLongW(nint window, int index);
    [LibraryImport(User)] private static partial nint SendMessageTimeoutW(nint window, uint message, nuint size,
        nint buffer, uint flags, uint timeout, out nuint result);
    [LibraryImport(User)] private static partial int GetWindowTextW(nint window, char* result, int size);
    [LibraryImport(User)] private static partial nint SetThreadDpiAwarenessContext(nint context);
    [LibraryImport("dwmapi.dll")] private static partial int DwmGetWindowAttribute(nint window, uint attribute,
        out int value, uint size);

    private readonly struct Dpi : IDisposable
    {
        private readonly nint original;
        public Dpi() => original = SetThreadDpiAwarenessContext(-4);
        public void Dispose() { if (original != 0) SetThreadDpiAwarenessContext(original); }
    }

    private static WindowRoot? Read(nint window, int? processId)
    {
        if (IsWindowVisible(window) == 0 || IsIconic(window) != 0 ||
            DwmGetWindowAttribute(window, 14, out int cloaked, 4) == 0 && cloaked != 0 ||
            GetWindowThreadProcessId(window, out int pid) == 0 || pid == 0 || pid == Environment.ProcessId ||
            processId != null && processId != pid ||
            GetWindowRect(window, out var rect) == 0 || !rect.Frame.HasArea) return null;
        char* buffer = stackalloc char[4096];
        string type = new(buffer, 0, Math.Max(0, GetClassNameW(window, buffer, 4096)));
        if (type is "Progman" or "WorkerW" or "Shell_TrayWnd" or "Shell_SecondaryTrayWnd") return null;
        string title = new(buffer, 0, Math.Max(0, GetWindowTextW(window, buffer, 4096)));
        string app = type;
        try
        {
            using var process = Process.GetProcessById(pid);
            app = process.ProcessName;
        }
        catch (Exception ex) when (ex is ArgumentException or InvalidOperationException or System.ComponentModel.Win32Exception) { }
        bool Hint(string key) => type.Contains(key, StringComparison.OrdinalIgnoreCase);
        string kind = type == "#32770" || Hint("dialog") ? "dialog" : type == "#32768" || Hint("menu") ? "menu" :
            Hint("sheet") ? "sheet" : Hint("tooltip") || Hint("popover") || Hint("flyout") ? "popover" : "window";
        return new(pid, window, kind, app, app + ".exe", title, rect.Frame);
    }

    public IReadOnlyList<WindowRoot> Windows(CancellationToken cancel, int? processId = null)
    {
        using var dpi = new Dpi();
        var roots = new List<WindowRoot>();
        var seen = new HashSet<nint>();
        for (var w = GetTopWindow(0); w != 0 && seen.Add(w); w = GetWindow(w, 2))
        {
            cancel.ThrowIfCancellationRequested();
            if (Read(w, processId) is { } current) roots.Add(current);
        }
        return roots;
    }

    private static void Verify(WindowRoot root)
    {
        if (root.Pid == Environment.ProcessId || root.Window == 0 || GetWindowThreadProcessId(root.Window, out int pid) == 0 ||
            pid != root.Pid || IsWindowVisible(root.Window) == 0 || IsIconic(root.Window) != 0 ||
            GetWindowRect(root.Window, out var rect) == 0 || rect.Frame != root.Frame)
            throw DesktopInput.Stale();
    }

    public UiNode Observe(WindowRoot root, CancellationToken cancel)
    {
        using var dpi = new Dpi();
        Verify(root);
        using var automation = new WindowsAutomation(root);
        return automation.Observe(cancel);
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct BitmapHeader
    {
        public int Size, Width, Height;
        public ushort Planes, Bpp;
        public uint Compression, ImageSize;
        public int XResolution, YResolution;
        public uint ColorsUsed, ColorsImportant;
    }

    [LibraryImport(Gdi)] private static partial nint CreateCompatibleDC(nint dc);
    [LibraryImport(Gdi)] private static partial int DeleteDC(nint dc);
    [LibraryImport(Gdi)] private static partial nint CreateDIBSection(nint dc, in BitmapHeader info, uint usage,
        out nint pixels, nint section, uint offset);
    [LibraryImport(Gdi)] private static partial int DeleteObject(nint handle);
    [LibraryImport(Gdi)] private static partial nint SelectObject(nint dc, nint bitmap);
    [LibraryImport(Gdi)] private static partial int GdiFlush();
    [LibraryImport(User)] private static partial int PrintWindow(nint window, nint dc, uint flags);

    private sealed class Dib : IDisposable
    {
        private readonly nint original, bitmap;
        public readonly nint Dc, Pixels;
        public Dib(int width, int height)
        {
            DesktopPixels.Validate(width, height);
            BitmapHeader info = new() { Size = sizeof(BitmapHeader), Width = width, Height = -height, Planes = 1, Bpp = 32 };
            Dc = CreateCompatibleDC(0);
            if (Dc != 0) bitmap = CreateDIBSection(Dc, info, 0, out Pixels, 0, 0);
            if (bitmap != 0) original = SelectObject(Dc, bitmap);
            if (original != 0 && original != -1 && Pixels != 0) return;
            Dispose();
            throw new ProtocolException("capture_failed", "Could not create the window capture bitmap.");
        }

        public void Dispose()
        {
            if (original != 0 && original != -1) SelectObject(Dc, original);
            if (bitmap != 0) DeleteObject(bitmap);
            if (Dc != 0) DeleteDC(Dc);
        }
    }

    public byte[] Capture(WindowRoot root)
    {
        using var dpi = new Dpi();
        Verify(root);
        int width = checked((int)root.Frame.W), height = checked((int)root.Frame.H);
        using var bitmap = new Dib(width, height);
        if (PrintWindow(root.Window, bitmap.Dc, 2) == 0 && PrintWindow(root.Window, bitmap.Dc, 0) == 0)
            throw new ProtocolException("capture_failed", "The window did not provide a screenshot.");
        GdiFlush();
        Verify(root);
        return DesktopPixels.Encode(bitmap.Pixels, width, height);
    }

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Point(int X, int Y);

    [LibraryImport(User, StringMarshalling = StringMarshalling.Utf16)]
    private static partial nint CreateWindowExW(uint extended, string className, string title, uint style, int x, int y,
        int width, int height, nint parent, nint menu, nint instance, nint data);

    [LibraryImport(User)] private static partial int DestroyWindow(nint window);
    [LibraryImport(User)] private static partial int ShowWindow(nint window, int command);
    [LibraryImport(User)] private static partial int UpdateLayeredWindow(nint window, nint destination, in Point position,
        in Point size, nint source, in Point origin, uint colorKey, in uint blend, uint flags);

    public void Feedback(WindowRoot root, ScreenPoint? from, ScreenPoint to, bool immediate, CancellationToken cancel)
    {
        using var dpi = new Dpi();
        Verify(root);
        const int side = 28;
        var marker = CreateWindowExW(0x080800A8, "STATIC", "", 0x88000000, 0, 0, side, side, 0, 0, 0, 0);
        if (marker == 0) return;
        try
        {
            using var dot = new Dib(side, side);
            var pixels = new Span<uint>((void*)dot.Pixels, side * side);
            for (int i = 0; i < pixels.Length; i++)
            {
                double r = double.Hypot(i % side - 13.5, i / side - 13.5);
                pixels[i] = r switch { < 4 or >= 10 and <= 12 => 0xff2877fb, < 5 or >= 9 and < 13 => 0xffffffff, _ => 0 };
            }
            var size = new Point(side, side);
            var origin = new Point(0, 0);
            uint blend = 0x01ff0000;
            foreach (var point in DesktopPixels.Motion(from, to, immediate))
            {
                cancel.ThrowIfCancellationRequested();
                var location = new Point((int)point.X - 14, (int)point.Y - 14);
                if (UpdateLayeredWindow(marker, 0, location, size, dot.Dc, origin, 0, blend, 2) == 0) break;
                ShowWindow(marker, 4);
                if (cancel.WaitHandle.WaitOne(immediate ? 15 : point == to ? 90 : 12)) cancel.ThrowIfCancellationRequested();
            }
        }
        finally { DestroyWindow(marker); }
    }
}

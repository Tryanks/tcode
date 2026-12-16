using System.Runtime.InteropServices;

namespace Tcode;

internal static partial class TerminalPlatform
{
#if !TCODE_BROWSER && !IOS && !ANDROID
    [LibraryImport("user32.dll")] private static partial int MessageBeep(uint type);
    [LibraryImport("/System/Library/Frameworks/AppKit.framework/AppKit")] private static partial void NSBeep();
    [LibraryImport("libgdk-3.so.0")] private static partial nint gdk_display_get_default();
    [LibraryImport("libgdk-3.so.0")] private static partial void gdk_display_beep(nint display);
#endif

    public static void Bell()
    {
#if !TCODE_BROWSER && !IOS && !ANDROID
        try
        {
            if (OperatingSystem.IsWindows()) MessageBeep(0);
            else if (OperatingSystem.IsMacOS()) NSBeep();
            else if (OperatingSystem.IsLinux() && LinuxClipboard.EnsureDisplay() && gdk_display_get_default() is var display && display != 0)
                gdk_display_beep(display);
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException) { }
#endif
    }

    public static void SelectPrimary(string text)
    {
#if !TCODE_BROWSER && !IOS && !ANDROID
        if (OperatingSystem.IsLinux())
            try { LinuxClipboard.SelectPrimary(text); }
            catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException) { }
#endif
    }

    public static string? Primary()
    {
#if !TCODE_BROWSER && !IOS && !ANDROID
        if (OperatingSystem.IsLinux())
            try { return LinuxClipboard.Primary(); }
            catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException) { }
#endif
        return null;
    }
}

#if !TCODE_BROWSER && !IOS && !ANDROID
internal static partial class LinuxClipboard
{
    [LibraryImport(Gtk, EntryPoint = "gtk_clipboard_set_text", StringMarshalling = StringMarshalling.Utf8)]
    private static partial void WriteText(nint clipboard, string text, int length);
    [LibraryImport(Gtk, EntryPoint = "gtk_clipboard_wait_for_text")]
    private static partial nint WaitForText(nint clipboard);
    [LibraryImport("libglib-2.0.so.0", EntryPoint = "g_free")]
    private static partial void FreeText(nint text);

    internal static bool EnsureDisplay()
    {
        if (initialized) return true;
        DisableSetLocale();
        return initialized = Init(0, 0) != 0;
    }

    internal static void SelectPrimary(string text)
    {
        if (!EnsureDisplay()) return;
        var primary = Clipboard(Atom("PRIMARY"));
        if (primary != 0) WriteText(primary, text, -1);
    }

    internal static string? Primary()
    {
        if (!EnsureDisplay()) return null;
        var primary = Clipboard(Atom("PRIMARY"));
        if (primary == 0) return null;
        nint text = WaitForText(primary);
        if (text == 0) return null;
        try { return Marshal.PtrToStringUTF8(text); }
        finally { FreeText(text); }
    }
}
#endif

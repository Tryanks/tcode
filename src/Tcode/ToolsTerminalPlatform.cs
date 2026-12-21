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
    [LibraryImport("libgdk-3.so.0", EntryPoint = "gdk_selection_owner_get")]
    private static partial nint SelectionOwner(nint selection);
    [LibraryImport("libglib-2.0.so.0", EntryPoint = "g_main_context_iteration")]
    private static partial int Iterate(nint context, int block);

    private static bool servingPrimary;

    internal static bool EnsureDisplay()
    {
        if (initialized) return true;
        DisableSetLocale();
        return initialized = Init(0, 0) != 0;
    }

    internal static void SelectPrimary(string text)
    {
        if (!EnsureDisplay()) return;
        var selection = Atom("PRIMARY");
        var primary = Clipboard(selection);
        if (primary == 0) return;
        WriteText(primary, text, -1);
        if (!servingPrimary && SelectionOwner(selection) != 0)
            _ = ServePrimary(selection);
    }

    // Other X11 clients request the text from the owner at paste time. Fuju
    // dispatches its own events, so GTK needs servicing while it owns PRIMARY.
    private static async Task ServePrimary(nint selection)
    {
        servingPrimary = true;
        try
        {
            using var timer = new PeriodicTimer(TimeSpan.FromMilliseconds(50));
            while (await timer.WaitForNextTickAsync())
            {
                for (int i = 0; i < 24 && Iterate(0, 0) != 0; ++i) { }
                if (SelectionOwner(selection) == 0) break;
            }
        }
        finally { servingPrimary = false; }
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

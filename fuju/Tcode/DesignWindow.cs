using Fuju;
using Fuju.Theming;

namespace Tcode;

internal static class DesignWindow
{
    // The visual fixture mirrors crates/ui/examples/phone.rs using a native Linux window. Production builds use the device OS.
#if TCODE_VISUAL_PHONE
    internal static bool MobileLayout => true;
#else
    internal static bool MobileLayout => OperatingSystem.IsAndroid() || OperatingSystem.IsIOS();
#endif
    internal static readonly Size Minimum = new(360, 480);
    internal static bool Desktop => !OperatingSystem.IsBrowser() && !OperatingSystem.IsAndroid() && !OperatingSystem.IsIOS();
    internal static bool CustomTitle => OperatingSystem.IsMacOS() || OperatingSystem.IsWindows();
    internal static bool Wayland { private get; set; }

    private static bool Glass => OperatingSystem.IsMacOSVersionAtLeast(26) && Environment.GetEnvironmentVariable("TCODE_NO_VIBRANCY") != "1";
    private static bool Tinted => OperatingSystem.IsWindows() || Wayland;
    private static readonly ColorToken Clear = ColorToken.Define(Color.Transparent, Color.Transparent);
    private static readonly ColorToken Opaque = ColorToken.Define(Theme.Light.Get(Design.Canvas).WithAlpha(1), Theme.Dark.Get(Design.Canvas).WithAlpha(1));

    // A supported backdrop supplies the material under the whole workspace. The chat sits over that same canvas.
    internal static ColorToken Canvas => AppWindow.Current.State == WindowState.FullScreen ? Opaque : Glass ? Clear : Tinted ? Design.Canvas : Opaque;
    // GPUI composites a page on the transparent native window. X11's solid Fuju window
    // uses the resulting sRGB fill for this surface (the dock has its own material).
    private static readonly ColorToken SolidPage = ColorToken.Define(Color.Hex(0xFAFAF8), Color.Hex(0x1A1D23));
    internal static readonly ColorToken CompactPageSurface = ColorToken.Define(Color.Hex(0xFDFDFB), Color.Hex(0x1B1E24));
    internal static ColorToken PageSurface => OperatingSystem.IsLinux() && !Wayland ? SolidPage : Design.Paper;
    internal static ColorToken ChatCanvas => Design.Compact ? CompactPageSurface : Clear;

    internal static Backdrop Material => OperatingSystem.IsWindows() ? new() { Windows = WindowsBackdrop.Acrylic } :
        Glass ? new() { MacOS = MacBackdrop.Glass(MacGlassStyle.Regular) } :
        Wayland ? new()
        {
            Linux = LinuxBackdrop.Blur,
            // Fuju composites this tint on Wayland. The Tcode root already draws its own theme tint.
            Windows = new WindowsBackdrop { AcrylicTint = new MaterialTint(Color.Transparent, 0, 0) }
        } : Backdrop.Solid;

    internal static void SetFallbackColors()
    {
        AppTheme.Light = AppTheme.Light.With(t => Design.Apply(t).Set(ThemeColors.WindowBackground, Opaque));
        AppTheme.Dark = AppTheme.Dark.With(t => Design.Apply(t).Set(ThemeColors.WindowBackground, Opaque));
    }
}

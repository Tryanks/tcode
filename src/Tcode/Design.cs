using System.Globalization;
using System.Text.Json;
using Fuju;
using Fuju.Accessibility;
using Fuju.Imaging;
using Fuju.Fluent;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

internal static partial class Design
{
    internal const float SidebarWidth = 255;
    internal static bool Compact => DesignWindow.MobileLayout && CompactFor(AppWindow.Current);
    internal static bool CompactFor(AppWindow window) => DesignWindow.MobileLayout && window.Size.Width < 900;

    internal static float TrafficInset => OperatingSystem.IsMacOS() && AppWindow.Current.State != WindowState.FullScreen ? 80 : 0;

    private static readonly System.Reflection.Assembly Assets = typeof(Design).Assembly;
    private static readonly HashSet<string> Resources = new(Assets.GetManifestResourceNames(), StringComparer.Ordinal);
    private static readonly Dictionary<string, ColorToken> Colors = LoadPalette();

    // Read the same tokens as the original client, including its trailing alpha byte.
    private static Dictionary<string, ColorToken> LoadPalette()
    {
        using var stream = Assets.GetManifestResourceStream("Tcode.Theme")!;
        using var document = JsonDocument.Parse(stream);
        var modes = document.RootElement.GetProperty("themes").EnumerateArray().ToDictionary(
            theme => theme.GetProperty("mode").GetString()!, theme => theme.GetProperty("colors"));
        return modes["light"].EnumerateObject().ToDictionary(p => p.Name,
            p => ColorToken.Define(Parse(p.Value), Parse(modes["dark"].GetProperty(p.Name))));
    }

    private static Color Parse(JsonElement value)
    {
        var hex = value.GetString()!.AsSpan(1);
        uint rgba = uint.Parse(hex, NumberStyles.HexNumber, CultureInfo.InvariantCulture);
        return hex.Length == 6 ? Color.Hex(rgba) : Color.Argb((rgba >> 8) | (rgba << 24));
    }

    internal static readonly ColorToken Ink = Colors["foreground"];
    internal static readonly ColorToken Muted = Colors["muted.foreground"];
    internal static readonly ColorToken Border = Colors["border"];
    internal static readonly ColorToken Input = Colors["input.border"];
    internal static readonly ColorToken Blue = Colors["primary.background"];
    internal static readonly ColorToken Active = Colors["list.active.background"];
    internal static readonly ColorToken Hover = Colors["list.hover.background"];
    internal static readonly ColorToken MutedSurface = Colors["muted.background"];
    internal static readonly ColorToken Secondary = Colors["secondary.background"];
    internal static readonly ColorToken Popover = Colors["popover.background"];
    internal static readonly ColorToken Sidebar = Colors["sidebar.background"];
    internal static readonly ColorToken SidebarInk = Colors["sidebar.foreground"];
    internal static readonly ColorToken Merged = Colors["merged"];
    internal static readonly ColorToken Positive = Colors["success.foreground"];
    internal static readonly ColorToken Negative = Colors["danger.foreground"];
    internal static readonly ColorToken Warning = Colors["warning.foreground"];
    internal static readonly ColorToken DangerFill = Colors["danger.background"];
    internal static readonly ColorToken WarningFill = Colors["warning.background"];
    internal static readonly ColorToken InfoFill = Colors["info.background"];
    internal static readonly ColorToken SuccessFill = Colors["success.background"];
    internal static readonly ColorToken Canvas = Colors["background"];
    internal static readonly ColorToken Scrim = ColorToken.Define(Color.Hex(0x1F2328).WithAlpha(0.32f), Color.Black.WithAlpha(0.5f));
    private static Elevation OverlayElevation(uint ink) => new(
        new Shadow(1, 3, Color.Argb(0x0F000000 | ink)), new Shadow(16, 60, Color.Argb(0x38000000 | ink)));
    internal static readonly ElevationToken OverlayShadow = ElevationToken.Define(
        OverlayElevation(0x1F2328), OverlayElevation(0), default);
    internal static readonly ColorToken Paper = ColorToken.Define(Color.Argb(0xF2FDFDFB), Color.Argb(0xF01B1E24));
    // GPUI's lifting_panel blends paper onto the opaque canvas before painting a docked drawer.
    // Use that resulting sRGB fill on the solid X11 desktop window to avoid alpha rounding twice.
    private static readonly ColorToken X11DockedPaper = ColorToken.Define(Color.Hex(0xFCFDFB), Color.Hex(0x1B1E24));
    internal static ColorToken DockedPaper => OperatingSystem.IsLinux() && !DesignWindow.Wayland && !Compact ? X11DockedPaper : Paper;
    internal static readonly FontFamily Sans = OperatingSystem.IsMacOS() || OperatingSystem.IsIOS() || OperatingSystem.IsWindows()
        ? FontFamily.System : FontFamily.FromResource(Assets, "Tcode.Fonts.DMSans");
    internal static readonly FontFamily Mono = OperatingSystem.IsMacOS() ? new FontFamily("Menlo")
        : OperatingSystem.IsWindows() ? new FontFamily("Consolas")
        : OperatingSystem.IsLinux() ? new FontFamily("DejaVu Sans Mono") : LoadLilex();
    internal static readonly FontFamily TerminalFont = OperatingSystem.IsLinux() ? LoadLilex() : Mono;

    private static FontFamily LoadLilex()
    {
        foreach (var face in new[] { "Bold", "Italic", "BoldItalic" })
            FontFamily.FromResource(Assets, "Tcode.Fonts.Lilex-" + face);
        return FontFamily.FromResource(Assets, "Tcode.Fonts.Lilex-Regular");
    }

    // Flyouts and editor chrome are drawn by Fuju itself. Give those transient surfaces
    // the same palette, type scale and radii as the nodes inside the main window.
    internal static ThemeBuilder Apply(ThemeBuilder theme)
    {
        var caption = new TextStyle(Sans, 12, 16);
        var body = new TextStyle(Sans, 14, 20);
        foreach (var token in new[] { FluentTextStyles.BodyLarge, FluentTextStyles.BodyLargeStrong,
            FluentTextStyles.Subtitle, FluentTextStyles.Title, FluentTextStyles.TitleLarge, FluentTextStyles.Display })
            theme.Set(token, Theme.Light.Get(token) with { Family = Sans });
        return theme.Set(ThemeColors.Foreground, Ink).Set(ThemeColors.ForegroundSecondary, Muted)
            .Set(ThemeColors.Surface, Popover).Set(ThemeColors.SurfaceBorder, Border)
            .Set(ThemeColors.Divider, Border).Set(ThemeColors.HoverFill, Hover)
            .Set(ThemeColors.PressedFill, Active).Set(ThemeColors.Accent, Blue)
            .Set(ThemeColors.Link, Blue).Set(ThemeColors.FocusOuter, Blue)
            .Set(ThemeColors.Success, Positive).Set(ThemeColors.Critical, Negative)
            .Set(ThemeColors.Caution, Warning).Set(ThemeTextStyles.Default, body)
            .Set(ThemeTextStyles.Small, caption).Set(ThemeMetrics.CornerRadius, 10)
            .Set(FluentMetrics.ControlCornerRadius, 10).Set(FluentMetrics.OverlayCornerRadius, 14)
            .Set(FluentColors.SubtleFillColorSecondary, Hover).Set(FluentColors.SubtleFillColorTertiary, Active)
            .Set(FluentColors.ControlStrokeColorDefault, Input).Set(FluentColors.SurfaceStrokeColorFlyout, Border)
            .Set(FluentColors.AccentFillColorDefault, Blue)
            .Set(FluentTextStyles.Default, body).Set(FluentTextStyles.Body, body)
            .Set(FluentTextStyles.BodyStrong, new TextStyle(Sans, 14, 20, 500))
            .Set(FluentTextStyles.Caption, caption);
    }

    internal static ImageNode Icon(string name, float size = 16)
    {
        string resource = "Tcode.Icons." + name;
        if (!Resources.Contains(resource)) resource = "Tcode.Icons.Bundled." + name;
        return Image(SvgSource.FromResource(Assets, resource)).Monochrome().Width(size).Height(size);
    }

    internal static Node IconButton(string name, string label, Action action, float size = 16, float target = 28) =>
        Row(Icon(name, size)).AlignItems(Align.Center).Justify(Justify.Center)
            .Width(target).Height(target).CornerRadius(6).Foreground(Ink)
            .Hover(s => s.Background(Hover)).Pressed(s => s.Background(Active))
            .Role(SemanticRole.Button).AccessibleName(label).ToolTip(label).Clickable(action);

    internal static Node Caption()
    {
        if (!OperatingSystem.IsWindows()) return Row();
        var window = AppWindow.Current;
        Node Button(string name, string text, FrameHit hit, Action run) =>
            Row(Icon(name, 16)).Width(46).Height(52).AlignItems(Align.Center).Justify(Justify.Center)
                .Foreground(Muted).Hover(s => s.Background(hit == FrameHit.CloseButton ? Colors["danger.background"] : Secondary))
                .Role(SemanticRole.Button).AccessibleName(text).Clickable(run).WindowButton(hit);
        return Row(Button("window-minimize", "Minimize", FrameHit.MinimizeButton, window.Minimize),
            Dynamic(() => window.State == WindowState.Maximized
                ? Button("window-restore", "Restore", FrameHit.MaximizeButton, window.Restore)
                : Button("window-maximize", "Maximize", FrameHit.MaximizeButton, window.Maximize)),
            Button("window-close", "Close", FrameHit.CloseButton, () => _ = window.Close()));
    }
}

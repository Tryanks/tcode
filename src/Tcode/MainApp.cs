using Fuju;
using Fuju.Theming;

namespace Tcode;

[Main]
public sealed class MainApp : App
{
    protected override bool QuitsWithLastWindow => OperatingSystem.IsMacOS();

    protected override Window MainWindow()
    {
        AppTheme.Design = new TcodeFluentDesign();
        DesignWindow.SetFallbackColors();
#if TCODE_BROWSER
        var machines = new BrowserRoot();
#elif TCODE_DESKTOP
        var machines = new Machines { UseTray = TrayIcon.IsSupported };
#else
        var machines = new Machines();
#endif
        var size = DevicePreferences.WindowSize;
        var minimum = DesignWindow.Desktop ? DesignWindow.Minimum : default;
        return new Window("Tcode", new Size(Math.Max(size.Width, minimum.Width), Math.Max(size.Height, minimum.Height)), () =>
        {
#if TCODE_MACOS
            DesignMacWindow.PositionTrafficLights();
#endif
            return machines;
        })
        {
            MinSize = minimum,
            TitleBar = DesignWindow.CustomTitle ? TitleBarStyle.Custom : TitleBarStyle.System,
            Backdrop = DesignWindow.Material,
            State = DesignWindow.Desktop && (bool?)DevicePreferences.Read("window_maximized") == true ? WindowState.Maximized : WindowState.Normal,
#if TCODE_DESKTOP
            PlacementKey = DevicePreferences.WindowPlacementKey,
#endif
#if TCODE_DESKTOP
            HidesOnClose = OperatingSystem.IsMacOS() || machines.UseTray,
#endif
            CanCloseAsync = machines.ConfirmQuit
        };
    }
}

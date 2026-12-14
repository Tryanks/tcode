using Fuju;
using Fuju.Theming;

namespace Tcode;

[Main]
public sealed class MainApp : App
{
    protected override Window MainWindow()
    {
        AppTheme.Design = new TcodeFluentDesign();
        DesignWindow.SetFallbackColors();
        var machines = new Machines();
        var size = DevicePreferences.WindowSize;
        var minimum = DesignWindow.Desktop ? DesignWindow.Minimum : default;
        return new Window("Tcode", new Size(Math.Max(size.Width, minimum.Width), Math.Max(size.Height, minimum.Height)), () =>
        {
#if TCODE_MACOS
            DesignMacWindow.PositionTrafficLights();
#endif
            return OperatingSystem.IsBrowser() ? new WindowMenuAnchor(machines) : (Node)machines;
        })
        {
            MinSize = minimum,
            TitleBar = DesignWindow.CustomTitle ? TitleBarStyle.Custom : TitleBarStyle.System,
            Backdrop = DesignWindow.Material,
            State = DesignWindow.Desktop && (bool?)DevicePreferences.Read("window_maximized") == true ? WindowState.Maximized : WindowState.Normal,
            CanCloseAsync = machines.ConfirmQuit
        };
    }
}

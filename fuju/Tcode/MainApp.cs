using Fuju;

namespace Tcode;

[Main]
public sealed class MainApp : App
{
    protected override Window MainWindow()
    {
        var machines = new Machines();
        return new Window("Tcode", DevicePreferences.WindowSize, () => machines)
        {
            State = !OperatingSystem.IsBrowser() && !OperatingSystem.IsIOS() && !OperatingSystem.IsAndroid() &&
                (bool?)DevicePreferences.Read("window_maximized") == true ? WindowState.Maximized : WindowState.Normal,
            CanCloseAsync = machines.ConfirmQuit
        };
    }
}

#if IOS
using CoreFoundation;
using Foundation;
using Fuju.Theming;

namespace Tcode;

internal static class MobilePower
{
    internal static void Watch(CancellationToken lifetime)
    {
        void Update()
        {
            if (lifetime.IsCancellationRequested) return;
            var system = NSProcessInfo.ProcessInfo;
            AppTheme.ReducesMotion = system.LowPowerModeEnabled ||
                system.ThermalState >= NSProcessInfoThermalState.Serious ? true : null;
        }
        var battery = NSProcessInfo.Notifications.ObservePowerStateDidChange((_, _) => DispatchQueue.MainQueue.DispatchAsync(Update));
        var heat = NSProcessInfo.Notifications.ObserveThermalStateDidChange((_, _) => DispatchQueue.MainQueue.DispatchAsync(Update));
        lifetime.Register(() =>
        {
            battery.Dispose();
            heat.Dispose();
        });
        Update();
    }
}
#endif

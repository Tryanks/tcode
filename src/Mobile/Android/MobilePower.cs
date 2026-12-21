#if ANDROID
using Android.Content;
using Android.OS;
using Fuju.Theming;

namespace Tcode;

internal static class MobilePower
{
    internal static void Watch(CancellationToken lifetime)
    {
        var context = Android.App.Application.Context;
        if (context.GetSystemService(Context.PowerService) is not PowerManager power) return;
        void Update()
        {
            if (lifetime.IsCancellationRequested) return;
            bool hot = OperatingSystem.IsAndroidVersionAtLeast(29) && power.CurrentThermalStatus >= ThermalStatus.Severe;
            bool? motion = power.IsPowerSaveMode || hot ? true : null;
            if (AppTheme.ReducesMotion == motion) return;
            AppTheme.ReducesMotion = motion;
            MobileDiagnostics.Record(motion == true ? "reduced-motion" : "system-motion");
        }

        if (OperatingSystem.IsAndroidVersionAtLeast(29))
        {
            var heat = new Thermal(Update);
            power.AddThermalStatusListener(heat);
            lifetime.Register(() =>
            {
                if (OperatingSystem.IsAndroidVersionAtLeast(29)) power.RemoveThermalStatusListener(heat);
                heat.Dispose();
            });
        }
        var battery = new Battery(Update);
        using var filter = new IntentFilter(PowerManager.ActionPowerSaveModeChanged);
        if (OperatingSystem.IsAndroidVersionAtLeast(33)) context.RegisterReceiver(battery, filter, ReceiverFlags.NotExported);
        else context.RegisterReceiver(battery, filter);
        lifetime.Register(() =>
        {
            context.UnregisterReceiver(battery);
            battery.Dispose();
            AppTheme.ReducesMotion = null;
        });
        Update();
    }

    private sealed class Battery(Action update) : BroadcastReceiver
    {
        public override void OnReceive(Context? context, Intent? intent) => update();
    }

    [System.Runtime.Versioning.SupportedOSPlatform("android29.0")]
    private sealed class Thermal(Action update) : Java.Lang.Object, PowerManager.IOnThermalStatusChangedListener
    {
        public void OnThermalStatusChanged(ThermalStatus status) => update();
    }
}
#endif

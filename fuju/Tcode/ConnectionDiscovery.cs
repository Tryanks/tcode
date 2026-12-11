#if ANDROID
using Android.Content;
using Android.Net.Wifi;
using System.Runtime.InteropServices;

namespace Tcode;

internal static partial class MobileDiscovery
{
    private static readonly object gate = new();
    private static WifiManager.MulticastLock? lease;
    internal const string LocalNetworkPermission = "android.permission.ACCESS_LOCAL_NETWORK";
    private static TaskCompletionSource<bool>? permission;

    internal static Task<bool> RequestLocalNetwork()
    {
        var context = Android.App.Application.Context;
        if (!OperatingSystem.IsAndroidVersionAtLeast(37)
            || context.CheckSelfPermission(LocalNetworkPermission) == Android.Content.PM.Permission.Granted)
            return Task.FromResult(true);
        lock (gate)
        {
            if (permission != null) return permission.Task;
            permission = new(TaskCreationOptions.RunContinuationsAsynchronously);
            using var open = new Intent(context, typeof(NetworkPermissionActivity));
            open.AddFlags(ActivityFlags.NewTask);
            try { context.StartActivity(open); }
            catch (Android.Content.ActivityNotFoundException) { permission.TrySetResult(false); }
            return permission.Task;
        }
    }

    internal static void PermissionResult(bool granted)
    {
        lock (gate) permission?.TrySetResult(granted);
    }

    [LibraryImport("tcode_fuju_mobile", EntryPoint = "tcode_mobile_multicast_callback")]
    private static unsafe partial void Register(delegate* unmanaged<byte, void> callback);

    internal static unsafe void Install() => Register(&SetMulticast);

    [UnmanagedCallersOnly]
    private static void SetMulticast(byte acquire)
    {
        lock (gate)
        {
            try
            {
                if (acquire != 0)
                {
                    if (lease == null)
                    {
                        var context = Android.App.Application.Context;
                        using var wifi = (WifiManager?)context.GetSystemService(Context.WifiService!);
                        lease = wifi?.CreateMulticastLock("Tcode machine discovery");
                        lease?.SetReferenceCounted(true);
                    }
                    lease?.Acquire();
                }
                else if (lease?.IsHeld == true) lease.Release();
            }
            catch (Java.Lang.RuntimeException error)
            {
                Android.Util.Log.Warn("Tcode", $"Multicast discovery unavailable: {error.Message}");
            }
        }
    }
}
[Android.App.Activity(Exported = false, ExcludeFromRecents = true, Theme = "@android:style/Theme.Translucent.NoTitleBar")]
public sealed class NetworkPermissionActivity : Android.App.Activity
{
    protected override void OnCreate(Android.OS.Bundle? state)
    {
        base.OnCreate(state);
        if (state == null) RequestPermissions([MobileDiscovery.LocalNetworkPermission], 1);
    }

    public override void OnRequestPermissionsResult(int code, string[] permissions, Android.Content.PM.Permission[] results)
    {
        base.OnRequestPermissionsResult(code, permissions, results);
        if (code != 1) return;
        MobileDiscovery.PermissionResult(results.Length > 0 && results[0] == Android.Content.PM.Permission.Granted);
        Finish();
    }
}
#endif

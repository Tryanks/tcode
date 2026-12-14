#if ANDROID
using Android.Net;

namespace Tcode;

internal static class MobileNetwork
{
    internal static void Watch(Action wake, CancellationToken lifetime)
    {
        var context = Android.App.Application.Context;
        if (context.GetSystemService(Android.Content.Context.ConnectivityService) is not ConnectivityManager manager)
            return;
        var callback = new Monitor(wake);
        manager.RegisterDefaultNetworkCallback(callback);
        lifetime.Register(() =>
        {
            manager.UnregisterNetworkCallback(callback);
            callback.Dispose();
        });
    }

    private sealed class Monitor(Action wake) : ConnectivityManager.NetworkCallback
    {
        public override void OnAvailable(Network network) => wake();
    }
}
#endif

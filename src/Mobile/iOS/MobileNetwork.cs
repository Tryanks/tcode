#if IOS
using CoreFoundation;
using Network;

namespace Tcode;

internal static class MobileNetwork
{
    internal static void Watch(Action wake, CancellationToken lifetime)
    {
        var monitor = new NWPathMonitor();
        monitor.SetQueue(DispatchQueue.MainQueue);
        monitor.SnapshotHandler = path =>
        {
            if (path.Status == NWPathStatus.Satisfied) wake();
        };
        monitor.Start();
        lifetime.Register(() =>
        {
            monitor.Cancel();
            monitor.Dispose();
        });
    }
}
#endif

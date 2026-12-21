#if !TCODE_BROWSER
using Tcode.Remote;
#endif

namespace Tcode;

internal sealed partial class Connection
{
#if !TCODE_BROWSER
    private readonly Lock previewLock = new();
    private readonly Dictionary<string, RemotePreview> previewRoutes = [];

    private async Task CloseAllPreviewsAsync()
    {
        RemotePreview[] active;
        lock (previewLock)
        {
            active = previewRoutes.Values.ToArray();
            previewRoutes.Clear();
        }
        foreach (var route in active) await route.DisposeAsync().ConfigureAwait(false);
    }

    private RemotePreview GetRoute(string slot, Action<string, string>? failure = null)
    {
        lock (previewLock)
        {
            lifetime.Token.ThrowIfCancellationRequested();
            if (previewRoutes.TryGetValue(slot, out var active)) return active;
            var route = new RemotePreview(remote ?? throw new IOException("Machine disconnected."));
            route.Failed += failure;
            previewRoutes.Add(slot, route);
            return route;
        }
    }
#endif

    internal Task<string> OpenPreviewProxyAsync(string slot, Action<string, string> failure)
    {
#if TCODE_BROWSER
        return Task.FromException<string>(new PlatformNotSupportedException());
#else
        return GetRoute(slot, failure).OpenProxyAsync(lifetime.Token);
#endif
    }

    internal Task ClosePreviewProxyAsync(string slot)
    {
#if !TCODE_BROWSER
        lock (previewLock)
            if (previewRoutes.Remove(slot, out var route)) return route.DisposeAsync().AsTask();
#endif
        return Task.CompletedTask;
    }

    internal Task<string> RoutePreviewAsync(string url, string? slot = null)
    {
#if !TCODE_BROWSER
        if (machine != "local")
        {
            lock (previewLock)
            {
                if (slot == null || !previewRoutes.TryGetValue(slot, out var route))
                    throw new IOException("The preview is closed.");
                return route.ResolveAsync(url, lifetime.Token);
            }
        }
#endif
        return Task.FromResult(url);
    }
}

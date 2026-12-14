using Fuju;

namespace Tcode;

public sealed partial class Workspace
{
    // Only root workspaces own a transport. Every open host (including hidden
    // tabs) keeps its own delivery queue and subscriptions while it is parked.
    private void ObserveMobileConnection()
    {
        parked = true;
        Effect.Start(() =>
        {
            var state = AppLifecycle.State;
            UpdateVisibility(state);
        });
#if IOS || ANDROID
        MobileNetwork.Watch(() => window.Post(NetworkReturned), Unmounted);
#endif
    }

    internal void UpdateVisibility(AppState state)
    {
        bool background = state < AppState.Inactive;
        if (parked == background || Unmounted.IsCancellationRequested) return;
        parked = background;
        if (background)
        {
            Online = false;
            reconnectScheduled = false;
            MobileDiagnostics.Record("parked");
            if (connection != null) _ = connection.DisposeAsync();
        }
        else if (connection?.CanRetry != false)
        {
            if (connection != null) MobileDiagnostics.Record("resuming");
            failures = 0;
            // Connect awaits disposal of the previous transport, then restores
            // the scope and subscriptions with the existing event cursors.
            _ = Connect();
        }
    }

    private void NetworkReturned()
    {
        if (parked || Unmounted.IsCancellationRequested || connection is not { CanRetry: true } current) return;
        if (reconnectScheduled || current.Closed)
        {
            failures = 0;
            _ = Connect();
        }
        else if (Online)
        {
            // iroh can migrate a healthy link. Check it before reconnecting.
            _ = CheckNetwork(current);
        }
    }

    private async Task CheckNetwork(Connection current)
    {
        try { await current.ProbeAsync(TimeSpan.FromSeconds(5)).ConfigureAwait(false); }
        catch (Exception failure) when (failure is IOException or ObjectDisposedException or OperationCanceledException)
        {
            window.Post(() =>
            {
                if (Current(current) && current.CanRetry) _ = Connect();
            });
        }
    }
}

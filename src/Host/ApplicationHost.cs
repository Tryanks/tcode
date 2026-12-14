using System.Text.Json.Nodes;

namespace Tcode.Host;

public static class ApplicationHost
{
    public static async Task<HostRuntime> OpenAsync(string directory, Action<JsonObject>? progress = null,
        CancellationToken cancel = default)
    {
        var host = new HostRuntime(directory);
        try
        {
            await ProfileStore.OpenAsync(host, progress, cancel);
            host.Register(new PreferencesModule())
                .Register(new HistoryModule())
                .Register(new ProviderModule())
                .Register(new SourceControlModule())
                .Register(new RemoteModule())
                .Register(new SessionModule())
                .Register(new Import.ExternalImportModule());
            await host.StartAsync();
            return host;
        }
        catch
        {
            await host.DisposeAsync();
            throw;
        }
    }
}

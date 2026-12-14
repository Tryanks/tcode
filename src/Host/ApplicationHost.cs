using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed record HostOptions(Web.BrowserOptions? Browser = null, bool? WebEnabled = null,
    ushort? Port = null, bool? RemoteEnabled = null, bool Pairing = true, bool Advertise = true,
    string? Name = null, JsonArray? Traverse = null);

public static class ApplicationHost
{
    public static async Task<HostRuntime> OpenAsync(string directory, Action<JsonObject>? progress = null,
        CancellationToken cancel = default, HostOptions? options = null)
    {
        var host = new HostRuntime(directory);
        try
        {
            await ProfileStore.OpenAsync(host, progress, cancel);
            options ??= new();
            var browser = new Web.BrowserModule(options.Browser, options.WebEnabled);
            if (options.Name is { } name) host.Settings["remote_host_name"] = name;
            if (options.Traverse != null) host.Settings["traverse"] = new JsonObject { ["sources"] = options.Traverse.DeepClone() };
            host.Register(new PreferencesModule())
                .Register(new HistoryModule())
                .Register(new ProviderModule())
                .Register(new SourceControlModule())
                .Register(new RemoteModule(port: options.Port, enabled: options.RemoteEnabled,
                    pairing: options.Pairing, advertise: options.Advertise))
                .Register(new SessionModule())
                .Register(new Import.ExternalImportModule())
                .Register(browser);
            await host.StartAsync();
            await host.OnHostAsync(() => browser.StartAsync(cancel));
            return host;
        }
        catch
        {
            await host.DisposeAsync();
            throw;
        }
    }
}

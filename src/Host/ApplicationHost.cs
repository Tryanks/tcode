using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed record HostOptions(Web.BrowserOptions? Browser = null, bool? WebEnabled = null,
    ushort? Port = null, bool? RemoteEnabled = null, bool Pairing = true, bool Advertise = true,
    string? Name = null, JsonArray? Traverse = null, bool StartChecks = false);

public static class ApplicationHost
{
    public static async Task SetPasswordAsync(string directory, string password, bool revoke, CancellationToken cancel = default)
    {
        ProfilePaths.CreatePrivateDirectory(directory);
        using var ownership = ProfilePaths.Own(directory);
        ProfilePaths.RequireRelocated(directory);
        var accounts = new Web.BrowserAccounts(directory, Environment.MachineName);
        await accounts.SetPasswordAsync(password, revoke, cancel);
    }

    public static async Task<HostRuntime> OpenAsync(string directory, Action<JsonObject>? progress = null,
        CancellationToken cancel = default, HostOptions? options = null, string? browserPassword = null)
    {
        var host = new HostRuntime(directory);
        try
        {
            await ProfileStore.OpenAsync(host, progress, cancel);
            options ??= new();
            var browser = new Web.BrowserModule(options.Browser, options.WebEnabled);
            if (options.Name is { } name) host.Settings["remote_host_name"] = name;
            if (options.Traverse != null) host.Settings["traverse"] = new JsonObject { ["sources"] = options.Traverse.DeepClone() };
            if (browserPassword != null)
            {
                var accounts = new Web.BrowserAccounts(directory, options.Name ?? Environment.MachineName);
                await accounts.SetPasswordAsync(browserPassword, revoke: false, cancel);
            }
            host.Register(new PreferencesModule())
                .Register(new HistoryModule())
                .Register(new ReleaseChecks())
                .Register(new ProviderModule(startChecks: options.StartChecks))
                .Register(new SourceControlModule())
                .Register(new RemoteModule(port: options.Port, enabled: options.RemoteEnabled,
                    pairing: options.Pairing, advertise: options.Advertise))
                .Register(new SessionModule())
                .Register(new ToolsModule())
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

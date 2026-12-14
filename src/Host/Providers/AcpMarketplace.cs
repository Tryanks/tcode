using System.Text.Json.Nodes;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host;

public sealed partial class ProviderModule
{
    private sealed record AcpInstall(long Id, string Name, CancellationTokenSource Stop);
    private readonly Dictionary<string, AcpInstall> installs = [];
    private JsonObject? registry;
    private string? registryError;
    private bool registryLoading;

    private void RegisterMarketplace()
    {
        host.Command("refresh_acp_registry", call =>
        {
            if (!registryLoading) Run(RefreshRegistryAsync());
            return Wire.Unit();
        });
        host.Command("install_acp_agent", InstallAcp);
        host.Command("cancel_acp_install", call =>
        {
            CancelInstall(call.Args.Required("id"));
            return Wire.Unit();
        });
    }

    private JsonArray MarketplaceItems()
        => AcpRegistry.Visible(registry).Select(agent =>
        {
            var id = agent.Required("id");
            return new JsonObject
            {
                ["id"] = id, ["name"] = agent.Required("name"), ["version"] = agent.Text("version") ?? "",
                ["description"] = agent.Text("description") ?? "", ["installed"] = profiles.Agents.ContainsKey(id),
                ["installing"] = installs.ContainsKey(id), ["supported"] = AcpRegistry.Recipe(agent, AcpRegistry.Platform) is not null
            };
        }).Copies();

    private string? NewerVersion(HarnessProfile profile)
    {
        if (profile.Kind != "acp" || HarnessVersion.Parse(profile.Settings.Text("version")) is not { } current) return null;
        var latest = AcpRegistry.Visible(registry).FirstOrDefault(agent => agent.Text("id") == profile.Id).Text("version");
        return HarnessVersion.Parse(latest) is { } version && version > current ? latest : null;
    }

    private async Task RefreshRegistryAsync()
    {
        registryLoading = true;
        registryError = null;
        var path = Path.Combine(host.DataDirectory, "acp-registry.json");
        try
        {
            if (File.Exists(path))
                try
                {
                    var cached = ParseObject(await File.ReadAllTextAsync(path, host.Stopping));
                    if (cached.Object("registry") is { } known && known["agents"] is JsonArray)
                    {
                        registry ??= known;
                        Publish();
                        if (NowSeconds - cached.Number("fetched_at") < 3600) return;
                    }
                }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Console.Error.WriteLine(e.Message); }
            registry = await AcpRegistry.FetchAsync(http, host.Stopping);
            var data = new JsonObject { ["registry"] = registry.Copy(), ["fetched_at"] = NowSeconds };
            await PrivateFile.WriteAsync(path, data.ToJsonString(), host.Stopping);
        }
        catch (Exception error) when (!host.Stopping.IsCancellationRequested)
        {
            if (registry is null) registryError = error.Message;
            else Console.Error.WriteLine($"Keeping the cached ACP registry. {error.Message}");
        }
        finally { registryLoading = false; Publish(); }
    }

    private JsonObject InstallAcp(HostCall call)
    {
        string id = call.Args.Required("id");
        if (installs.ContainsKey(id)) return Wire.Unit();
        var recipe = AcpRegistry.Visible(registry).FirstOrDefault(agent => agent.Text("id") == id)
            ?? throw new ProtocolException("unknown_acp_agent", "Refresh the ACP registry to choose a published agent.");
        var job = new AcpInstall(host.NextOperationId(), recipe.Required("name"), CancellationTokenSource.CreateLinkedTokenSource(host.Stopping));
        installs.Add(id, job);
        InstallEvent("started", job, id);
        Publish();
        Run(InstallAcpAsync(id, recipe.Copy(), job));
        return Wire.Unit();
    }

    private void CancelInstall(string id)
    {
        if (!installs.Remove(id, out var job)) return;
        job.Stop.Cancel();
        InstallEvent("cancelled", job);
        Publish();
    }

    private async Task InstallAcpAsync(string id, JsonObject recipe, AcpInstall job)
    {
        try
        {
            var result = await Task.Run(() => AcpRegistry.InstallAsync(recipe, host.DataDirectory, http, job.Stop.Token), job.Stop.Token);
            if (installs.GetValueOrDefault(id) != job || job.Stop.IsCancellationRequested) return;
            installs.Remove(id);
            if (profiles.Agents.Object(id) is { } existing)
                foreach (string key in new[] { "enabled", "env", "launch_args" })
                    if (existing[key] is { } value) result[key] = value.DeepClone();
            profiles.Agents[id] = result;
            host.NotifySettingsChanged();
            if (startChecks && !listings.ContainsKey("acp:" + id)) BeginListing(profiles.Acp(id));
            InstallEvent("succeeded", job);
        }
        catch (Exception error) when (job.Stop.IsCancellationRequested || installs.GetValueOrDefault(id) == job)
        {
            if (installs.GetValueOrDefault(id) == job)
            {
                installs.Remove(id);
                if (!job.Stop.IsCancellationRequested) InstallEvent("failed", job, detail: error.Message);
            }
        }
        finally { job.Stop.Dispose(); Publish(); }
    }

    private void InstallEvent(string action, AcpInstall job, string? id = null, string? detail = null)
    {
        var row = new JsonObject { ["operation"] = job.Id, ["name"] = job.Name };
        if (id is not null) row["id"] = id;
        if (detail is not null) row["detail"] = detail;
        host.Notify("toast", Wire.Tag("acp_install_" + action, row));
    }
}

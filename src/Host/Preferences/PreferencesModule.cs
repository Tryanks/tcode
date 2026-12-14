using System.Text.Json.Nodes;
using Tcode.Host.Providers;

namespace Tcode.Host;

public sealed class PreferencesModule : IHostModule, IAsyncDisposable
{
    private HostRuntime host = null!;
    private Task? measuring;
    private JsonObject? usage;

    public void Register(HostRuntime runtime)
    {
        host = runtime;
        host.Settings = HostSettings.Load(host.Settings);
        host.Query("ping", _ => Wire.Tag("pong"));
        host.Command("patch_settings", Patch);
        host.Command("reset_settings", Reset);
        host.Command("set_sidebar_collapsed", call =>
        {
            host.Settings["sidebar_collapsed"] = call.Args["collapsed"]?.GetValue<bool>()
                ?? throw new ProtocolException("decode_error", "Missing sidebar position.");
            host.NotifySettingsChanged();
            return Wire.Unit();
        });
        host.Command("write_relaunch_marker", WriteMarker);
        host.Command("clear_relaunch_marker", ClearMarker);
        host.Command("apply_pending_relaunch", ApplyRelaunch);
        host.Command("shutdown_all_and_flush", StopAsync);
        host.Command("measure_disk_usage", call => { BeginMeasure(call); return Wire.Unit(); });
        host.Topic("scope", Scope);
        host.Topic("settings", call => Wire.Tag("settings_snapshot", HostSettings.ForPeer(host.Settings, call.Peer)));
        host.Topic("runtime_events", static _ => (JsonObject?)null);
        host.Topic("storage_migration", _ => Wire.Tag("storage_migration_replaced", null));
        host.Topic("disk_usage", DiskUsage);
    }

    private JsonObject Scope(HostCall call)
    {
        var peer = call.Peer;
        var scope = Wire.Tag("full");
        if (peer.SpaceId is { } space)
        {
            var projects = new JsonArray(host.Projects.Where(p => peer.AllowsProject(p.Key))
                .Select(p => p.Value.DeepClone()).ToArray());
            scope = Wire.Tag("space", new JsonObject
            {
                ["space_id"] = space, ["space_name"] = peer.SpaceName ?? space,
                ["projects"] = projects, ["providers"] = Choices(peer), ["policy"] = peer.Policy?.DeepClone()
            });
        }
        var content = new JsonObject { ["scope"] = scope, ["host_unix_ms"] = Wire.Now };
        if (peer.ViewOnly) content["view_only"] = true;
        if (peer.Full && !peer.IsLocal) content["home"] = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        return Wire.Tag("scope_snapshot", content);
    }

    private JsonArray Choices(HostPeer peer)
    {
        JsonArray options = [];
        if (host.Providers is not IProviderCatalog providers) return options;
        var access = peer.Policy?["agents"];
        foreach (var profile in providers.Catalog.Profiles)
        {
            var row = profile.Settings;
            if ((bool?)row["enabled"] == false) continue;
            var id = profile.Kind == "acp" ? "acp" : profile.Id;
            var grant = (access?["content"] as JsonArray)?.OfType<JsonObject>()
                .FirstOrDefault(g => (string?)g["profile_id"] == id);
            if (grant == null && (string?)access?["type"] == "only") continue;
            if (profile.Kind == "acp" && grant != null &&
                (grant["acp_agents"] is not JsonArray agents || !agents.Any(a => (string?)a == profile.Id))) continue;
            var models = ProviderCatalog.Models(host.Providers, profile.Kind, id, profile.Kind == "acp" ? profile.Id : null);
            bool limited = (string?)grant?["models"]?["type"] == "only";
            var allowed = grant?["models"]?["content"] as JsonArray;
            for (int i = models.Count - 1; i >= 0; i--)
            {
                var model = (string?)models[i]?["id"];
                if (limited && allowed?.Any(m => (string?)m == model) != true ||
                    row["hidden_models"] is JsonArray hidden && hidden.Any(m => (string?)m == model))
                    models.RemoveAt(i);
            }
            if (limited && models.Count == 0) continue;
            var option = new JsonObject
            {
                ["provider"] = profile.Kind, ["profile_id"] = id, ["models"] = models,
                ["name"] = row.Trimmed("display_name") ?? row.Trimmed("name") ?? profile.Harness.Name
            };
            if (profile.Kind == "acp") option["acp_agent_id"] = profile.Id;
            options.Add(option);
        }
        return options;
    }

    private JsonObject Patch(HostCall call)
    {
        var patch = call.Args["patch"] as JsonObject ?? throw new ProtocolException("decode_error", "Missing setting.");
        var settings = HostSettings.Apply(host.Settings, call.Peer, patch);
        host.Settings = settings;
        host.NotifySettingsChanged();
        if ((string?)patch["type"] == "language")
            host.Notify("effect", Wire.Tag("apply_locale", new JsonObject { ["language"] = settings["language"]?.DeepClone() }));
        return Wire.Unit();
    }

    private JsonObject Reset(HostCall call)
    {
        Full(call);
        host.Settings = HostSettings.Load(null);
        host.NotifySettingsChanged();
        host.Notify("effect", Wire.Tag("apply_locale", new JsonObject { ["language"] = null }));
        return Wire.Unit();
    }

    private static void Full(HostCall call)
    {
        if (!call.Peer.Full) throw new ProtocolException("out_of_scope", "Full host access is required.");
    }

    private static void Local(HostCall call)
    {
        if (!call.Peer.IsLocal) throw new ProtocolException("out_of_scope", "This operation requires the local desktop.");
    }

    private JsonObject WriteMarker(HostCall call)
    {
        Local(call);
        host.Extras["relaunch"] = new JsonObject
        {
            ["section"] = call.Args.Required("reopen_settings"),
            ["session_id"] = (string?)call.Args["session_id"], ["time"] = Wire.Now
        };
        return Wire.Unit();
    }

    private JsonObject ClearMarker(HostCall call)
    {
        Local(call);
        host.Extras.Remove("relaunch");
        return Wire.Unit();
    }

    private JsonObject ApplyRelaunch(HostCall call)
    {
        Local(call);
        var saved = host.Extras["relaunch"] as JsonObject;
        host.Extras.Remove("relaunch");
        return Wire.Tag("pending_relaunch_section", new JsonObject
        {
            ["section"] = (string?)saved?["section"], ["session_id"] = (string?)saved?["session_id"]
        });
    }

    private async Task<JsonObject> StopAsync(HostCall call)
    {
        Local(call);
        if (host.SessionsDriver is { } driver)
        {
            var sessions = host.Sessions.Values.ToArray();
            await Task.WhenAll(sessions.Select(s => driver.StopAsync(s, call.Cancel)));
        }
        await host.FlushAsync(call.Cancel);
        return Wire.Unit();
    }

    private JsonObject DiskUsage(HostCall call)
    {
        Full(call);
        if (usage == null && measuring == null) BeginMeasure(call);
        return Wire.Tag("disk_usage_replaced", new JsonObject
        {
            ["last"] = usage?.DeepClone(), ["measuring"] = measuring is { IsCompleted: false }
        });
    }

    private void BeginMeasure(HostCall call)
    {
        Full(call);
        if (measuring is { IsCompleted: false }) return;
        var accounts = new List<UsageDirectory>();
        if (host.Providers is IProviderCatalog providers)
        {
            foreach (var profile in providers.Catalog.Profiles)
            {
                var path = (string?)profile.Settings["home_path"] ?? profile.Harness.DefaultHome;
                if (string.IsNullOrWhiteSpace(path)) continue;
                if (path.StartsWith("~/", StringComparison.Ordinal))
                    path = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), path[2..]);
                if (Path.IsPathFullyQualified(path)) accounts.Add(new(profile.Kind, profile.Id, path));
            }
        }
        measuring = MeasureAsync(accounts);
        host.Invalidate("disk_usage");
    }

    private async Task MeasureAsync(List<UsageDirectory> accounts)
    {
        try
        {
            usage = await Task.Run(() => UsageDirectory.Measure(host.DataDirectory, accounts, host.Stopping), host.Stopping);
        }
        catch (OperationCanceledException) when (host.Stopping.IsCancellationRequested) { return; }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            host.Notify("error", Wire.Tag("file_unreadable", new JsonObject { ["error"] = e.Message }));
        }
        host.Post(() => host.Invalidate("disk_usage"));
    }

    public async ValueTask DisposeAsync()
    {
        if (measuring != null) await measuring;
    }
}

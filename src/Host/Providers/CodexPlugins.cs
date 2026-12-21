using System.Text.Json.Nodes;
using static Tcode.Host.Providers.PluginListing;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class PluginDriver
{
    private JsonObject PluginCwd() => new() { ["cwds"] = new JsonArray(command.Cwd) };

    private async Task<PluginListing> ListCodexAsync(CancellationToken token)
    {
        await using var pipe = await CodexApi.ConnectAsync(command, token);
        var replies = await Task.WhenAll(pipe.RequestAsync("plugin/list", PluginCwd(), token),
            pipe.RequestAsync("plugin/installed", PluginCwd(), token), pipe.RequestAsync("config/read", [], token),
            pipe.RequestAsync("skills/list", PluginCwd(), token), pipe.RequestAsync("hooks/list", PluginCwd(), token));
        var result = CodexPlugins(replies[0], replies[1], replies[2], replies[3], replies[4]);
        var paths = replies[0].Rows("marketplaces").Concat(replies[1].Rows("marketplaces"))
            .GroupBy(row => row.Required("name")).ToDictionary(group => group.Key, group => group.Select(row => row.Text("path")).OfType<string>().FirstOrDefault());
        await DetailsAsync(result.Entries, async entry =>
        {
            string market = entry.Ensure("source").Required("marketplace");
            string? path = paths.GetValueOrDefault(market);
            if (path is null && !entry.Rows("installations").Any()) return;
            var reply = await pipe.RequestAsync("plugin/read", CodexReference(market, path, entry.Required("name")), token);
            CodexDetails(entry, reply.Object("plugin") ?? throw new InvalidDataException("Missing plugin detail."));
        }, token);
        return result;
    }

    private static JsonObject CodexReference(string market, string? path, string name) => new()
    {
        ["pluginName"] = name, [path is null ? "remoteMarketplaceName" : "marketplacePath"] = path ?? market
    };

    internal static PluginListing CodexPlugins(JsonObject listed, JsonObject installed, JsonObject config, JsonObject skills, JsonObject hooks)
    {
        if (listed["marketplaces"] is not JsonArray || installed["marketplaces"] is not JsonArray)
            throw new InvalidDataException("Unexpected Codex plugin list.");
        var result = new PluginListing();
        var configured = config.Object("config").Object("marketplaces") ?? new JsonObject();
        var all = listed.Rows("marketplaces").Concat(installed.Rows("marketplaces")).ToLookup(row => row.Required("name"));
        var removable = new List<string>();
        foreach (var market in all.Select(group => group.Key).Union(configured.Select(pair => pair.Key)))
        {
            var group = all[market];
            var setup = configured.Object(market);
            string? path = group.Select(row => row.Text("path")).OfType<string>().FirstOrDefault();
            string? location = null;
            if (path is not null && Directory.GetParent(path) is { Name: "plugins", Parent: { Name: ".agents" } parent })
                location = parent.Parent?.FullName;
            string kind = market is "openai-curated" or "openai-curated-remote" or "openai-api-curated" or "openai-bundled"
                or "openai-primary-runtime" ? "official" : setup.Text("source_type") switch
                {
                    "git" => "git", "local" => "local_path", null when path is not null || !group.Any() => "local_path", _ => "unknown"
                };
            result.Market(market, setup.Text("source") ?? location ?? path ?? (group.Any() ? market : ""), kind, location);
            bool remove = configured.ContainsKey(market) && kind != "official";
            foreach (var plugin in group.SelectMany(row => row.Rows("plugins")).GroupBy(row => row.Required("id")).Select(rows => rows.Last()))
            {
                string id = plugin.Required("id"), name = plugin.Required("name");
                string? version = plugin.Text("version"), local = plugin.Text("localVersion");
                bool present = plugin.Flag("installed"), enabled = plugin.Flag("enabled");
                string source = plugin.Object("source").Text("type") switch { "git" => "git", "npm" => "npm", _ => kind };
                var entry = result.Add(id, name, source, market, version ?? local, plugin.Object("interface").Text("shortDescription"),
                    Tri(present ? enabled : null));
                foreach (var (key, field) in new[] { ("install_policy", "installPolicy"), ("auth_policy", "authPolicy"),
                    ("availability", "availability"), ("disabled_reason", "disabledReason") })
                    if (plugin.Text(field) is { } value) Diagnostic(entry, key, value);
                if (!present)
                {
                    if (plugin.Text("installPolicy") != "NOT_AVAILABLE" && plugin.Text("availability") is null or "AVAILABLE")
                        Offer(entry, "install");
                    continue;
                }
                remove = false;
                if (local is not null && version is not null && version != local) entry["latest_version"] = version;
                var selected = hooks.Rows("data").SelectMany(row => row.Rows("hooks")).Where(row => row.Text("pluginId") == id).ToList();
                var files = skills.Rows("data").SelectMany(row => row.Rows("skills")).Where(row => row.Text("pluginId") == id)
                    .Select(row => row.Text("path")).Concat(selected.Select(row => row.Text("sourcePath"))).OfType<string>();
                Installed(entry, location: CacheRoot(files, market, name), version: local ?? version, enabled: enabled);
                var declared = entry.Ensure("declared");
                if (enabled)
                    declared["untrusted_hooks"] = StringArray(selected.Where(row => row.Text("trustStatus") is "untrusted" or "modified")
                        .Select(row => row.Text("eventName")).OfType<string>().Distinct());
                Offer(entry, "uninstall");
                Toggle(entry);
            }
            if (remove) removable.Add(market);
        }
        result.MarketOperations(removable);
        result.Errors.AddRange(listed.Rows("marketplaceLoadErrors").Concat(installed.Rows("marketplaceLoadErrors"))
            .Select(row => $"{row.Text("marketplacePath")}: {row.Text("message")}").Distinct());
        return result;
    }

    private static string? CacheRoot(IEnumerable<string> paths, string market, string name)
    {
        foreach (var path in paths)
            for (var node = Directory.GetParent(path); node is not null; node = node.Parent)
                if (node.Parent is { } plugin && plugin.Name == name && plugin.Parent is { } source && source.Name == market &&
                    source.Parent is { Name: "cache", Parent.Name: "plugins" }) return node.FullName;
        return null;
    }

    internal static void CodexDetails(JsonObject entry, JsonObject detail)
    {
        if (detail.Trimmed("description") is { } value) entry["description"] = value;
        var declared = entry.Ensure("declared");
        declared["skills"] = StringArray(detail.Rows("skills").Select(row => row.Required("name")));
        declared["hooks"] = StringArray(detail.Rows("hooks").Select(row => row.Required("eventName")).Distinct());
        declared["mcp_servers"] = StringArray(detail.Strings("mcpServers"));
        declared["apps"] = StringArray(detail.Rows("apps").Select(row => row.Required("name")));
    }

    private async Task<PluginResult> ApplyCodexAsync(PluginChange change, CancellationToken token)
    {
        await using var pipe = await CodexApi.ConnectAsync(command, token);
        async Task<JsonObject> InstallAsync()
        {
            var list = await pipe.RequestAsync("plugin/list", PluginCwd(), token);
            foreach (var market in list.Rows("marketplaces"))
                if (market.Rows("plugins").FirstOrDefault(row => row.Text("id") == change.Id) is { } plugin &&
                    plugin.Text("installPolicy") != "NOT_AVAILABLE" && plugin.Text("availability") is null or "AVAILABLE")
                    return await pipe.RequestAsync("plugin/install", CodexReference(market.Required("name"), market.Text("path"),
                        plugin.Required("name")), token);
            throw new InvalidOperationException($"No marketplace offers {change.Id}.");
        }
        var result = change.Action switch
        {
            "install" => await InstallAsync(),
            "uninstall" => await pipe.RequestAsync("plugin/uninstall", new() { ["pluginId"] = change.Id }, token),
            "enable" or "disable" => await pipe.RequestAsync("config/value/write", new()
            {
                ["keyPath"] = ProviderPluginCommand.EnabledKey(change.Id) ?? throw new InvalidDataException("Invalid plugin identifier."),
                ["value"] = change.Action == "enable", ["mergeStrategy"] = "upsert"
            }, token),
            "add_marketplace" => await pipe.RequestAsync("marketplace/add", new() { ["source"] = change.Id }, token),
            "remove_marketplace" => await pipe.RequestAsync("marketplace/remove", new() { ["marketplaceName"] = change.Id }, token),
            _ => throw new InvalidOperationException("Unsupported Codex plugin action.")
        };
        var notes = new JsonArray();
        if (change.Action == "install")
        {
            var apps = result.Rows("appsNeedingAuth").Select(row => row.Text("installUrl") is { } url
                ? $"{row.Text("name")} ({url})" : row.Text("name")).OfType<string>().ToArray();
            if (apps.Length > 0) notes.Add(new JsonArray("apps_needing_auth", string.Join(", ", apps)));
        }
        if (change.Action == "add_marketplace" && result.Flag("alreadyAdded")) notes.Add(new JsonArray("already_added", "true"));
        return new(notes);
    }
}

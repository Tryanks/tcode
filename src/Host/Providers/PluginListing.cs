using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed class PluginListing
{
    internal List<JsonObject> Entries { get; } = [];
    internal List<JsonObject> Markets { get; } = [];
    internal List<JsonObject> MarketActions { get; } = [];
    internal List<string> Errors { get; } = [];

    internal JsonObject Add(string id, string name, string source, string? marketplace = null,
        string? version = null, string? description = null, string enabled = "unknown")
    {
        var entry = new JsonObject
        {
            ["id"] = id, ["name"] = name, ["description"] = description, ["version"] = version, ["enabled"] = enabled,
            ["source"] = new JsonObject { ["marketplace"] = marketplace, ["kind"] = source },
            ["installations"] = new JsonArray(), ["actions"] = new JsonArray(), ["errors"] = new JsonArray(),
            ["diagnostics"] = new JsonArray()
        };
        Entries.Add(entry);
        return entry;
    }

    internal void Market(string name, string source, string kind, string? path)
        => Markets.Add(new JsonObject { ["name"] = name, ["source"] = source, ["kind"] = kind, ["location"] = path });

    internal string MarketKind(string? name)
        => Markets.FirstOrDefault(market => market.Text("name") == name).Text("kind") ?? "unknown";

    internal void MarketOperations(IEnumerable<string>? removable = null)
    {
        MarketActions.Add(new JsonObject { ["type"] = "add" });
        foreach (var name in removable ?? Markets.Select(market => market.Required("name")))
            MarketActions.Add(new JsonObject
            {
                ["type"] = "remove", ["marketplace"] = name,
                ["uninstalls"] = StringArray(Entries.Where(entry => entry.Rows("installations").Any() &&
                    entry.Object("source").Text("marketplace") == name).Select(row => row.Required("id")))
            });
    }

    internal JsonArray? Removal(string name) => MarketActions.FirstOrDefault(row => row.Text("type") == "remove" &&
        row.Text("marketplace") == name)?["uninstalls"] as JsonArray;

    internal static void Installed(JsonObject entry, string scope = "user", string? location = null, string? version = null,
        bool? enabled = null, bool elsewhere = false)
    {
        var row = new JsonObject { ["scope"] = scope, ["location"] = location, ["version"] = version, ["scope_enabled"] = enabled };
        if (elsewhere) row["other_project"] = true;
        entry["installations"]!.AsArray().Add(row);
    }

    internal static string Tri(bool? value) => value switch { true => "yes", false => "no", null => "unknown" };

    internal static void Offer(JsonObject entry, string action, string scope = "user")
        => entry["actions"]!.AsArray().Add(new JsonObject { ["type"] = action, ["scope"] = scope });

    internal static void Toggle(JsonObject entry, string scope = "user", bool? value = null)
    {
        var state = value is null ? entry.Text("enabled") : Tri(value);
        if (state != "yes") Offer(entry, "enable", scope);
        if (state != "no") Offer(entry, "disable", scope);
    }

    internal static void Diagnostic(JsonObject entry, string key, string text)
        => entry["diagnostics"]!.AsArray().Add(new JsonArray(key, text));
}

internal sealed record PluginAcceptance(string Command, string Hash, string? Mode, string NativeText);

internal sealed record PluginResult(JsonArray Diagnostics, PluginAcceptance? Acceptance = null)
{
    internal static PluginResult Message(string? value)
        => new(string.IsNullOrWhiteSpace(value) ? [] : new JsonArray(new JsonArray("message", value.Trim())));
}

internal sealed record PluginChange(string Operation, string Action, string Id, string? Scope, JsonObject Fields)
{
    internal static PluginChange Parse(string operation, JsonObject fields)
    {
        if (operation == "set_provider_plugin_enabled" && (fields["enabled"] is not JsonValue value || !value.TryGetValue<bool>(out _)))
            throw new ProtocolException("decode_error", "Missing or invalid enabled state.");
        string action = operation switch
        {
            "install_provider_plugin" => "install", "uninstall_provider_plugin" => "uninstall",
            "set_provider_plugin_enabled" => fields.Flag("enabled") ? "enable" : "disable", "update_provider_plugin" => "update",
            "add_provider_marketplace" => "add_marketplace", "remove_provider_marketplace" => "remove_marketplace",
            _ => throw new ProtocolException("plugin_action_unavailable", "Unrecognized plugin operation.")
        };
        string id = fields.Required(action switch { "add_marketplace" => "source", "remove_marketplace" => "name", _ => "entry_id" });
        return new(operation, action, action == "add_marketplace" ? id.Trim() : id, fields.Text("scope"), fields.Copy());
    }

    internal JsonObject Target => Action switch
    {
        "add_marketplace" => Wire.Tag(Action, new JsonObject { ["source"] = Id }),
        "remove_marketplace" => Wire.Tag(Action, new JsonObject { ["name"] = Id }),
        _ => Wire.Tag("plugin", new JsonObject { ["action"] = Action, ["scope"] = Scope, ["plugin"] = Id })
    };

    internal bool Offered(string provider, PluginListing listing, bool project)
    {
        if (ProviderPluginCommand.Arguments(provider, Operation, Fields) is null) return false;
        if (!project && Scope is "local" or "project") return false;
        var capabilities = ProviderCapabilities.Plugins(provider);
        return Action switch
        {
            "add_marketplace" => capabilities.Flag("marketplaces") && listing.MarketActions.Any(row => row.Text("type") == "add"),
            "remove_marketplace" => capabilities.Flag("marketplaces") && listing.Removal(Id) is not null,
            "install" when capabilities.Flag("source_install") => capabilities.Strings("scopes").Contains(Scope),
            _ => capabilities.Strings("actions").Contains(Action) && listing.Entries.Any(item => item.Text("id") == Id &&
                item.Rows("actions").Any(row => row.Text("type") == Action && row.Text("scope") == Scope))
        };
    }
}

internal sealed partial class PluginDriver(HarnessProfile profile, HarnessCommand command, bool project)
{
    internal Task<PluginListing> ListAsync(CancellationToken token) => profile.Kind switch
    {
        "claude_code" or "grok" => ListMarketAsync(token),
        "codex" => ListCodexAsync(token),
        "antigravity" => ListAntigravityAsync(token),
        "pi" => ListPiAsync(token),
        "open_code" => ListOpenCodeAsync(token),
        _ => throw new NotSupportedException("This provider does not expose its plugins.")
    };

    internal async Task<PluginResult> ApplyAsync(PluginChange change, string? accepted, CancellationToken token)
    {
        var args = ProviderPluginCommand.Arguments(profile.Kind, change.Operation, change.Fields, accepted)
            ?? throw new InvalidOperationException("Unsupported plugin action.");
        if (profile.Kind == "codex") return await ApplyCodexAsync(change, token);
        if (profile.Kind == "open_code" && change.Action == "update")
        {
            await using var server = new OpenCodeServer(command, [], token);
            await server.StartAsync(token);
            return PluginResult.Message(Output(await server.Client().Append(args).RunAsync(token, 600)));
        }
        var result = await command.Append(args).RunAsync(token, 600);
        if (profile.Kind == "claude_code" && change.Action is not ("add_marketplace" or "remove_marketplace")) return ClaudeResult(result);
        if (profile.Kind == "grok")
        {
            if (change.Action == "install" && result.Code != 0 && GrokTrust(result.Error) is { } consent)
            {
                if (accepted != consent.Hash) return new([], consent);
                result = await command.Append(args).Append("--trust").RunAsync(token, 600);
            }
            if (change.Action == "update") return GrokUpdate(Output(result));
        }
        return PluginResult.Message(Output(result));
    }

    private static string Output(CommandResult result)
    {
        if (result.Code != 0 && string.IsNullOrWhiteSpace(result.Error) && !string.IsNullOrWhiteSpace(result.Output))
            throw new InvalidOperationException(result.Output.Trim());
        return result.RequireSuccess();
    }

    private static JsonArray Listed(string text, string name)
    {
        try
        {
            if (JsonNode.Parse(text) is JsonArray list) return list;
        }
        catch (JsonException) { }
        throw new InvalidDataException($"Unexpected output from {name}.");
    }

    private async Task DetailsAsync(IEnumerable<JsonObject> entries, Func<JsonObject, Task> load, CancellationToken cancel)
    {
        using var gate = new SemaphoreSlim(4, 4);
        await Task.WhenAll(entries.Select(async entry =>
        {
            await gate.WaitAsync(cancel);
            try { await load(entry); }
            catch (Exception error) when (!cancel.IsCancellationRequested)
            { PluginListing.Diagnostic(entry, "details_error", command.Redact(error.Message)); }
            finally { gate.Release(); }
        }));
    }
}

using System.Text.Json.Nodes;
using Tomlyn;
using Tomlyn.Model;
using Tomlyn.Serialization;

namespace Tcode.Host.Providers;

[TomlSerializable(typeof(TomlTable))]
internal partial class ProviderTomlContext : TomlSerializerContext;

internal static class NativeMcp
{
    internal static async Task<JsonArray> ListAsync(HarnessProfile profile, HarnessCommand command, CancellationToken cancel)
    {
        if (!profile.Harness.NativeMcp) throw new InvalidOperationException("This provider has no native MCP configuration.");
        var home = profile.ConfigDirectory(command);
        if (profile.Kind == "open_code")
        {
            var documents = await OpenCodeConfigAsync(command, cancel);
            return List(documents.SelectMany(d => d.Object("mcp").Object("servers") ?? new JsonObject()));
        }
        var path = profile.Kind switch
        {
            "codex" => Path.Combine(home, "config.toml"),
            "pi" => Path.Combine(home, "mcp.json"),
            "antigravity" => Path.Combine(home, ".gemini", "config", "mcp_config.json"),
            _ => Path.Combine(command.Environment.GetValueOrDefault("CLAUDE_CONFIG_DIR")
                ?? Environment.GetEnvironmentVariable("CLAUDE_CONFIG_DIR")
                ?? Path.GetDirectoryName(home)!, ".claude.json")
        };
        string contents;
        try { contents = await File.ReadAllTextAsync(path, cancel); }
        catch (Exception e) when (e is FileNotFoundException or DirectoryNotFoundException) { return []; }
        if (string.IsNullOrWhiteSpace(contents)) return [];
        TomlTable? table;
        try
        {
            if (profile.Kind != "codex") return List(JsonNode.Parse(contents).Object("mcpServers") ?? new JsonObject());
            table = TomlSerializer.Deserialize(contents, ProviderTomlContext.Default.TomlTable);
        }
        catch (TomlException) { throw new InvalidDataException($"The MCP configuration at {path} is not valid TOML."); }
        catch (System.Text.Json.JsonException error)
        {
            throw new InvalidDataException($"Invalid JSON at {path}, line {error.LineNumber + 1}.");
        }
        var servers = new JsonObject();
        if (table is not null && table.TryGetValue("mcp_servers", out var mcps) && mcps is TomlTable config)
            foreach (var (name, value) in config)
            {
                if (value is not TomlTable entry) continue;
                var fields = new JsonObject();
                foreach (var (key, property) in entry)
                {
                    if ((key is "url" or "command") && property is string text) fields[key] = text;
                    if ((key is "enabled" or "disabled") && property is bool flag) fields[key] = flag;
                }
                servers[name] = fields;
            }
        return List(servers);
    }

    internal static async Task<JsonObject[]> OpenCodeConfigAsync(HarnessCommand command, CancellationToken cancel)
    {
        var path = (await command.Append("debug", "paths", "config").RunAsync(cancel)).RequireSuccess().Trim();
        var config = (await command.Append("debug", "config", "--standalone").RunAsync(cancel)).RequireSuccess();
        if (JsonNode.Parse(config) is not JsonArray sources)
            throw new InvalidDataException("Expected OpenCode configuration sources.");
        return sources.OfType<JsonObject>().Where(source => source.Text("type") == "document"
            && Path.GetDirectoryName(source.Text("path")) == path).Select(source => source.Object("info")).OfType<JsonObject>().ToArray();
    }

    private static JsonArray List(IEnumerable<KeyValuePair<string, JsonNode?>> entries)
    {
        var rows = new SortedDictionary<string, JsonObject>(StringComparer.Ordinal);
        foreach (var (name, node) in entries)
        {
            if (node is not JsonObject server) continue;
            var command = server.Text("command") ?? server.Strings("command").FirstOrDefault();
            string? target = command;
            if (command is null && (server.Text("url") ?? server.Text("serverUrl")) is { } endpoint)
            {
                if (Uri.TryCreate(endpoint, UriKind.Absolute, out var uri) && !string.IsNullOrEmpty(uri.Host))
                    target = uri.GetComponents(UriComponents.SchemeAndServer, UriFormat.UriEscaped);
                else target = endpoint.Split('/', '?', '#')[0].Split('@')[^1];
            }
            if (string.IsNullOrWhiteSpace(target)) continue;
            rows[name] = new JsonObject
            {
                ["name"] = name, ["remote"] = command is null, ["target"] = target,
                ["enabled"] = server.Flag("enabled", true) && !server.Flag("disabled")
            };
        }
        return rows.Values.Copies();
    }
}

using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.PluginListing;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class PluginDriver
{
    private async Task<PluginListing> ListAntigravityAsync(CancellationToken cancel)
        => AntigravityPlugins(Output(await command.Append("plugin", "list", "--json").RunAsync(cancel)));

    internal static PluginListing AntigravityPlugins(string text)
    {
        var result = new PluginListing();
        if (string.IsNullOrWhiteSpace(text)) return result;
        foreach (var row in Listed(text, "agy plugin list --json").OfType<JsonObject>().OrderBy(row => row.Text("name"), StringComparer.Ordinal))
        {
            var name = row.Required("name");
            var source = row.Text("source");
            var kind = source switch
            {
                null => "unknown", "antigravity-plugins-official" => "official",
                _ when source.StartsWith("https://", StringComparison.Ordinal) || source.StartsWith("http://", StringComparison.Ordinal) => "git",
                _ when source.StartsWith('/') || source.StartsWith('.') => "local_path", _ => "third_party"
            };
            var version = row.Text("version");
            var enabled = (bool?)row["enabled"];
            var entry = result.Add(kind == "official" ? $"{name}@{source}" : name, name, kind,
                kind is "official" or "third_party" ? source : null, version, row.Text("description"), Tri(enabled));
            Installed(entry, location: row.Text("path"), version: version, enabled: enabled);
            var declared = new JsonObject();
            foreach (var field in new[] { "skills", "agents", "hooks", "mcpServers" })
                declared[field == "mcpServers" ? "mcp_servers" : field] = row[field]?.DeepClone();
            entry["declared"] = declared;
            Toggle(entry);
            Offer(entry, "uninstall");
        }
        return result;
    }

    private static string SourceKind(string source)
    {
        if (source.StartsWith("git:", StringComparison.Ordinal) || source.StartsWith("github:", StringComparison.Ordinal) ||
            source.Contains("://", StringComparison.Ordinal)) return "git";
        if (source.StartsWith('.') || source.StartsWith('/') || source.StartsWith('~') || Path.IsPathFullyQualified(source))
            return "local_path";
        return "npm";
    }

    private static string SourceName(string source)
    {
        if (source.StartsWith("npm:", StringComparison.Ordinal)) source = source[4..];
        if (SourceKind(source) == "npm") return source.LastIndexOf('@') is var split && split > 0 ? source[..split] : source;
        var name = source.TrimEnd('/', '\\').Split('/', '\\', ':')[^1];
        return name.EndsWith(".git", StringComparison.Ordinal) ? name[..^4] : name;
    }

    private async Task<PluginListing> ListPiAsync(CancellationToken cancel)
    {
        var list = project ? command.Append("list", "--approve") : command.Append("list");
        return PiPlugins(Output(await list.RunAsync(cancel)), project);
    }

    internal static PluginListing PiPlugins(string text, bool includeProject)
    {
        var result = new PluginListing();
        var unread = new List<string>();
        string? scope = null;
        string? source = null;
        void Finish(string? location = null)
        {
            if (scope is null || source is null) return;
            if (scope != "project" || includeProject)
            {
                string[] protocols = ["npm:", "git:", "github:", "http:", "https:", "ssh:", "builtin:"];
                string id = location is not null && !protocols.Any(prefix => source.StartsWith(prefix, StringComparison.Ordinal))
                    ? location : source;
                var entry = result.Entries.FirstOrDefault(row => row.Text("id") == id) ?? result.Add(id, SourceName(id), SourceKind(id));
                Installed(entry, scope, location);
                Offer(entry, "uninstall", scope);
                Offer(entry, "update", scope);
            }
            source = null;
        }
        foreach (var line in text.ReplaceLineEndings("\n").Split('\n'))
        {
            var value = line.Trim();
            if (value.Length == 0 || value == "No packages installed.") continue;
            int indent = line.Length - line.TrimStart().Length;
            if (indent == 0 && value is "User packages:" or "Project packages:")
            {
                Finish();
                scope = value == "User packages:" ? "user" : "project";
            }
            else if (indent == 2 && scope is not null)
            {
                Finish();
                source = value.EndsWith(" (filtered)", StringComparison.Ordinal) ? value[..^11] : value;
            }
            else if (indent == 4 && source is not null) Finish(value);
            else unread.Add(line);
        }
        Finish();
        Unread(result, "pi list", unread);
        return result;
    }

    private static void Unread(PluginListing result, string cmd, List<string> lines)
    {
        if (lines.Count > 0) result.Errors.Add($"{cmd} printed lines Tcode could not read.\n{string.Join('\n', lines)}");
    }

    private async Task<JsonObject[]> OpenCodePluginFilesAsync(CancellationToken cancel)
    {
        var (path, documents) = await OpenCodeServer.GlobalConfigAsync(command, cancel);
        if (!Path.IsPathFullyQualified(path)) return documents;
        string cli = Path.Join(path, "cli.json");
        if (!File.Exists(cli)) return documents;
        var options = new JsonDocumentOptions { AllowTrailingCommas = true, CommentHandling = JsonCommentHandling.Skip };
        var info = JsonNode.Parse(await File.ReadAllTextAsync(cli, cancel), documentOptions: options) as JsonObject
            ?? throw new InvalidDataException("Expected an OpenCode CLI configuration object.");
        return [.. documents, info];
    }

    private async Task<PluginListing> ListOpenCodeAsync(CancellationToken cancel)
    {
        var documents = await OpenCodePluginFilesAsync(cancel);
        var configured = documents.SelectMany(doc => doc["plugins"] as JsonArray ?? [])
            .Select(plugin => plugin is JsonValue ? plugin.ToString() : plugin.Text("package")).OfType<string>().Where(id =>
                !id.StartsWith('-') && id != "*" && !id.EndsWith(".*", StringComparison.Ordinal) && !id.StartsWith("opencode.", StringComparison.Ordinal))
            .Distinct(StringComparer.Ordinal).ToArray();
        if (configured.Length == 0) return new();
        await using var server = new OpenCodeServer(command, [], cancel);
        await server.StartAsync(cancel);
        var client = server.Client();
        async Task<(string Text, string? Error)> ReadAsync(string action)
        {
            try
            {
                var output = await client.Append("plugin", action).RunAsync(cancel);
                return (action == "check" && output.Output.Length > 0 ? output.Output : Output(output), null);
            }
            catch (Exception e) when (!cancel.IsCancellationRequested)
            {
                return ("", $"opencode plugin {action}. {client.Redact(e.Message)}");
            }
        }
        var messages = await Task.WhenAll(ReadAsync("list"), ReadAsync("check"));
        var result = OpenCodePlugins(configured, messages[0].Text, messages[1].Text);
        foreach (var message in messages)
            if (message.Error is { } error) result.Errors.Add(error);
        return result;
    }

    internal static PluginListing OpenCodePlugins(string[] configured, string text, string check)
    {
        var result = new PluginListing();
        var loaded = new Dictionary<string, (string Id, string? Version)>();
        var status = new Dictionary<string, string>();
        var unread = new List<string>();
        int version = -1, source = -1;
        foreach (var line in text.ReplaceLineEndings("\n").Split('\n'))
        {
            if (string.IsNullOrWhiteSpace(line) || line == "No plugins found") continue;
            if (version < 0)
            {
                int v = line.IndexOf("  VERSION  ", StringComparison.Ordinal);
                int s = line.IndexOf("  SOURCE", StringComparison.Ordinal);
                if (v >= 0 && s > v && line.StartsWith("ID ", StringComparison.Ordinal)) (version, source) = (v + 2, s + 2);
                else unread.Add(line);
            }
            else if (line.Length > source && line[..version].TrimEnd() is { Length: > 0 } name &&
                line[version..source].TrimEnd() is { Length: > 0 } current)
                loaded[line[source..]] = (name, current == "-" ? null : current);
            else unread.Add(line);
        }
        Unread(result, "opencode plugin list", unread);
        unread.Clear();
        foreach (var line in check.ReplaceLineEndings("\n").Split('\n'))
        {
            if (string.IsNullOrWhiteSpace(line) || !line.StartsWith(' ')) continue;
            var value = line.Trim();
            int at = value.LastIndexOf(" (", StringComparison.Ordinal);
            if (at > 0 && value.EndsWith(')')) status[value[..at].Split((char[]?)null, 2)[0]] = value[(at + 2)..^1];
            else unread.Add(line);
        }
        Unread(result, "opencode plugin check", unread);
        foreach (var package in configured)
        {
            var (id, installed) = loaded.GetValueOrDefault(package);
            var entry = result.Add(package, SourceName(package), SourceKind(package), version: installed);
            Installed(entry, version: installed);
            Offer(entry, "uninstall");
            Offer(entry, "update");
            if ((status.GetValueOrDefault(package) ?? (id is null ? null : status.GetValueOrDefault(id))) is { } state && state != "current")
                entry["errors"]!.AsArray().Add("opencode plugin check: " + state);
        }
        return result;
    }
}

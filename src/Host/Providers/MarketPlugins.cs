using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.PluginListing;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class PluginDriver
{
    private async Task<PluginListing> ListMarketAsync(CancellationToken token)
    {
        bool claude = profile.Kind == "claude_code";
        var replies = await Task.WhenAll(
            command.Append("plugin", "list", "--json", "--available").RunAsync(token),
            command.Append("plugin", "marketplace", "list", "--json").RunAsync(token));
        var rows = Output(replies[0]);
        var markets = Listed(Output(replies[1]), "plugin marketplace list");
        var result = claude ? ClaudePlugins(ParseObject(rows) ?? throw new InvalidDataException("Unexpected Claude plugin list."),
            markets, project ? command.Cwd : null) : GrokPlugins(Listed(rows, "grok plugin list"), markets);
        await DetailsAsync(result.Entries.Where(row => row.Rows("installations").Any(install =>
            !claude || !project || !install.Flag("other_project") && install.Text("scope") is "project" or "local")), async entry =>
        {
            var id = entry.Required(claude ? "id" : "name");
            if (id.StartsWith('-')) throw new InvalidDataException("Invalid plugin id.");
            var details = Output(await command.Append("plugin", "details", id).RunAsync(token));
            if (claude) ClaudeDetails(entry, details);
            else GrokDetails(entry, details);
        }, token);
        return result;
    }

    internal static PluginResult ClaudeResult(CommandResult result)
    {
        var lines = result.Output.ReplaceLineEndings("\n").Split('\n').Where(s => !string.IsNullOrWhiteSpace(s)).ToArray();
        if (ParseObject(lines.LastOrDefault()) is not { } reply) return PluginResult.Message(Output(result));
        if (reply.Text("outcome") == "ok")
        {
            var diagnostics = new JsonArray();
            if (reply.Text("command") == "update")
            {
                foreach (var (key, field) in new[] { ("update_outcome", "updateOutcome"), ("old_version", "oldVersion"),
                    ("new_version", "newVersion"), ("message", "message") })
                    if (reply.Text(field) is { } value) diagnostics.Add(new JsonArray(key, value));
            }
            return new(diagnostics);
        }
        if (reply.Text("failureCode") == "command_source_refused" && reply.Object("shownCommand") is { } shown &&
            shown.Trimmed("command") is { } run && shown.Trimmed("sha256") is { } digest)
            return new([], new(run, digest, shown.Text("mode"), lines.Length > 1 ? string.Join('\n', lines[..^1]) : reply.Text("message") ?? ""));
        throw new InvalidOperationException(reply.Text("message") ?? reply.Text("failureCode") ?? reply.ToJsonString());
    }

    private static bool SameDirectory(string? left, string? right)
    {
        if (left is null || right is null) return false;
        static string Canonical(string path)
        {
            var full = Path.TrimEndingDirectorySeparator(Path.GetFullPath(path));
            try { return Directory.ResolveLinkTarget(full, true)?.FullName ?? full; }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { return full; }
        }
        return string.Equals(Canonical(left), Canonical(right), OperatingSystem.IsWindows()
            ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal);
    }

    internal static PluginListing ClaudePlugins(JsonObject list, JsonArray markets, string? cwd)
    {
        var result = new PluginListing();
        foreach (var row in markets.OfType<JsonObject>())
        {
            string name = row.Required("name"), source = row.Text("source") ?? "";
            string kind = name == "claude-plugins-official" || row.Text("repo") == "anthropics/claude-plugins-official"
                ? "official" : source switch
                {
                    "directory" or "file" => "local_path", "github" or "git" => "git", "url" => "third_party",
                    "npm" => "npm", _ => "unknown"
                };
            result.Market(name, row.Text("repo") ?? row.Text("url") ?? row.Text("path") ?? source, kind, row.Text("installLocation"));
        }
        foreach (var group in list.Rows("installed").Where(row => row.Text("scope") is "user" or "local" or "project" or "managed")
            .GroupBy(row => row.Required("id")))
        {
            string id = group.Key;
            int at = id.LastIndexOf('@');
            string? market = at > 0 ? id[(at + 1)..] : null;
            string? version = group.First().Text("version");
            var entry = result.Add(id, at > 0 ? id[..at] : id, result.MarketKind(market), market, version,
                enabled: Tri((bool?)group.First()["enabled"]));
            var servers = group.SelectMany(row => (row.Object("mcpServers") ?? []).Select(pair => pair.Key)).Distinct();
            entry["declared"] = new JsonObject { ["mcp_servers"] = StringArray(servers) };
            foreach (var install in group)
            {
                string scope = install.Required("scope");
                bool elsewhere = scope is "local" or "project" && !SameDirectory(cwd, install.Text("projectPath"));
                bool? enabled = scope switch
                {
                    "project" when !elsewhere => (bool?)install["projectEnabled"],
                    "local" when !elsewhere => (bool?)install["enabled"],
                    "user" when cwd is null => (bool?)install["enabled"],
                    _ => null
                };
                if (install.Text("version") != version) entry["version"] = null;
                Installed(entry, scope, install.Text("installPath"), install.Text("version"), enabled, elsewhere);
            }
        }
        var byId = result.Entries.ToDictionary(entry => entry.Required("id"), StringComparer.Ordinal);
        foreach (var row in list.Rows("available"))
        {
            string id = row.Required("pluginId");
            string? market = row.Text("marketplaceName");
            string kind = row["source"] switch
            {
                JsonValue => result.MarketKind(market) switch
                {
                    "official" => "official", "local_path" => "local_path", "unknown" => "unknown", _ => "third_party"
                },
                JsonObject source => source.Text("source") switch
                {
                    "command" => "command", "github" or "git" or "git-subdir" or "url" => "git",
                    "npm" => "npm", "directory" or "file" => "local_path", _ => "unknown"
                },
                _ => "unknown"
            };
            if (byId.TryGetValue(id, out var installed))
            {
                installed["description"] = row.Text("description");
                installed.Ensure("source")["kind"] = kind;
            }
            else byId.Add(id, result.Add(id, row.Required("name"), kind, market, row.Text("version"), row.Text("description")));
        }
        string[] scopes = cwd is null ? ["user"] : ["user", "project", "local"];
        foreach (var entry in result.Entries)
        {
            var here = entry.Rows("installations").Where(row => !row.Flag("other_project")).ToArray();
            foreach (var scope in scopes)
                if (!here.Any(row => row.Text("scope") == scope)) Offer(entry, "install", scope);
            foreach (var scope in here.Select(row => row.Required("scope")).Distinct())
            {
                Offer(entry, "update", scope);
                if (scope != "managed") Offer(entry, "uninstall", scope);
            }
            if (here.Length > 0)
                foreach (var scope in scopes)
                    Toggle(entry, scope, (bool?)here.FirstOrDefault(row => row.Text("scope") == scope)?["scope_enabled"]);
        }
        result.MarketOperations();
        return result;
    }

    internal static void ClaudeDetails(JsonObject entry, string text)
    {
        bool inventory = false, done = false, complete = true;
        foreach (var line in text.ReplaceLineEndings("\n").Split('\n', StringSplitOptions.TrimEntries))
        {
            if (line.StartsWith("Always-on:", StringComparison.Ordinal))
                entry["always_on"] = line[10..].Trim().Split("  ")[0].Trim();
            if (line.StartsWith("Description:", StringComparison.Ordinal))
                entry["description"] ??= line[12..].Trim();
            if (line == "Component inventory") { inventory = true; continue; }
            if (!inventory || done) continue;
            if (line.Length == 0) { done = true; continue; }
            int at = line.IndexOf(" (", StringComparison.Ordinal), end = line.IndexOf(')');
            string? key = at < 0 ? null : line[..at] switch
            {
                "Skills" => "skills", "Agents" => "agents", "Hooks" => "hooks",
                "MCP servers" => "mcp_servers", "LSP servers" => "lsp_servers", _ => null
            };
            if (key is null || end < at + 2 || !int.TryParse(line[(at + 2)..end], out var amount))
            {
                complete = false;
                continue;
            }
            var names = line[(end + 1)..].Trim().Split("  (")[0].Split(", ", StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries);
            if (names.Length == amount) entry.Ensure("declared")[key] = StringArray(names);
            else complete = false;
        }
        if (!inventory || !complete) Diagnostic(entry, "details", text.TrimEnd());
    }

    internal static PluginAcceptance? GrokTrust(string errors)
    {
        string native = errors.Trim();
        string[] parts = native.Split("re-run with --trust:", 2);
        if (parts.Length != 2 || parts[1].Split('\n', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries)
            .FirstOrDefault() is not { } run || !run.EndsWith(" --trust", StringComparison.Ordinal)) return null;
        return new(run, Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(native))), null, native);
    }

    internal static PluginResult GrokUpdate(string text)
    {
        string message = text.Trim();
        int at = message.IndexOf(": ", StringComparison.Ordinal), open = message.IndexOf(" (", StringComparison.Ordinal),
            arrow = message.IndexOf(" -> ", StringComparison.Ordinal);
        if (at < 0 || open <= at + 2 || arrow <= open + 2 || !message.EndsWith(')') || message.Contains('\n'))
            return PluginResult.Message(message);
        return new(new JsonArray(new JsonArray("update_outcome", message[(at + 2)..open]),
            new JsonArray("old_version", message[(open + 2)..arrow]), new JsonArray("new_version", message[(arrow + 4)..^1])));
    }

    internal static PluginListing GrokPlugins(JsonArray list, JsonArray markets)
    {
        var result = new PluginListing();
        foreach (var row in markets.OfType<JsonObject>())
        {
            string source = row.Required("kind");
            string kind = source switch { "local" => "local_path", "git" => "git", _ => "unknown" };
            result.Market(row.Required("name"), row.Object("source").Text("path") ?? row.Object("source").Text("url") ?? source, kind, null);
        }
        var shared = list.OfType<JsonObject>().Where(row => row.Text("status") == "installed").Select(row => row.Text("repo_key"))
            .OfType<string>().CountBy(value => value).Where(pair => pair.Value > 1).Select(pair => pair.Key).ToHashSet();
        foreach (var row in list.OfType<JsonObject>())
        {
            if (row.Text("status") is not ("installed" or "available")) continue;
            string name = row.Required("name");
            string? market = row.Text("marketplace");
            var entry = result.Add(market is null ? name : $"{name}@{market}", name, result.MarketKind(market),
                market, row.Text("version"), row.Text("description"));
            if (row.Text("status") == "available") Offer(entry, "install");
            else
            {
                Installed(entry, location: row.Text("path"), version: row.Text("version"));
                if (market is not null) Offer(entry, "update");
                if (row.Text("repo_key") is not { } repo || !shared.Contains(repo)) Offer(entry, "uninstall");
            }
        }
        result.MarketOperations();
        return result;
    }

    private static void GrokDetails(JsonObject entry, string text)
    {
        var lines = text.ReplaceLineEndings("\n").Split('\n', StringSplitOptions.TrimEntries);
        string? Field(string key) => lines.FirstOrDefault(line => line.StartsWith(key, StringComparison.Ordinal))?[key.Length..].Trim();
        entry["description"] ??= Field("description:");
        if (entry.Object("source").Text("marketplace") is null)
            entry.Ensure("source")["kind"] = Field("kind:")?.Split(':')[0] switch
            {
                "local" => "local_path", "git" => "git", _ => "unknown"
            };
        Diagnostic(entry, "details", text.TrimEnd());
    }
}

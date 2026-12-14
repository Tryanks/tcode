using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal static class CodexApi
{
    internal static HarnessCommand Server(HarnessCommand command, IEnumerable<McpEndpoint>? servers = null)
    {
        var args = new List<string> { "app-server" };
        var secrets = command.Secrets.ToList();
        foreach (var endpoint in servers ?? [])
        {
            args.Add("-c");
            args.Add($"mcp_servers.{endpoint.Name}={{url=\"{endpoint.Url.AbsoluteUri}\",http_headers={{Authorization=\"Bearer {endpoint.Bearer}\"}}}}");
            secrets.Add(endpoint.Bearer);
        }
        return command with { Arguments = args, Secrets = secrets };
    }

    internal static async Task InitializeAsync(JsonPipe pipe, CancellationToken cancel)
    {
        await pipe.RequestAsync("initialize", new JsonObject
        {
            ["clientInfo"] = new JsonObject { ["name"] = "tcode", ["title"] = "Tcode", ["version"] = typeof(CodexApi).Assembly.GetName().Version?.ToString() },
            ["capabilities"] = new JsonObject { ["experimentalApi"] = true }
        }, cancel);
        await pipe.NotifyAsync("initialized", null, cancel);
    }

    internal static async Task<JsonPipe> ConnectAsync(HarnessCommand command, CancellationToken cancel)
    {
        var pipe = await JsonPipe.OpenAsync(Server(command), false, cancel);
        try
        {
            pipe.StartReading();
            await InitializeAsync(pipe, cancel);
            return pipe;
        }
        catch { await pipe.DisposeAsync(); throw; }
    }

    internal static async Task<JsonArray> PagesAsync(JsonPipe pipe, string method, JsonObject args, CancellationToken cancel)
    {
        var entries = new JsonArray();
        var cursors = new HashSet<string>();
        while (true)
        {
            var response = await pipe.RequestAsync(method, args.Copy(), cancel);
            foreach (var row in response.Rows("data")) entries.Add(row.DeepClone());
            if (response.Trimmed("nextCursor") is not { } next) return entries;
            if (!cursors.Add(next)) throw new InvalidDataException($"Repeated page cursor from {method}.");
            args["cursor"] = next;
        }
    }

    internal static async Task<JsonArray> ModelsAsync(JsonPipe pipe, string home, CancellationToken cancel)
    {
        var entries = await PagesAsync(pipe, "model/list", new JsonObject(), cancel);
        var path = Path.Combine(home, "models_cache.json");
        JsonObject? cached = null;
        if (File.Exists(path)) cached = ParseObject(await File.ReadAllTextAsync(path, cancel));
        var models = new JsonArray();
        foreach (var row in entries.OfType<JsonObject>())
        {
            if (row.Flag("hidden") || (row.Trimmed("model") ?? row.Trimmed("id")) is not { } id) continue;
            var options = new JsonArray();
            var efforts = new JsonArray();
            foreach (var effort in row.Rows("supportedReasoningEfforts"))
            {
                if (effort.Trimmed("reasoningEffort") is not { } value) continue;
                var label = value == "xhigh" ? "Extra High" : char.ToUpperInvariant(value[0]) + value[1..];
                efforts.Add(Choice(value, label, effort.Trimmed("description")));
            }
            if (efforts.Count > 0) options.Add(Select("reasoningEffort", "Reasoning", efforts, row.Text("defaultReasoningEffort"), "effort"));
            var tiers = new JsonArray(Choice("default", "Standard"));
            foreach (var tier in row.Rows("serviceTiers"))
            {
                if (tier.Trimmed("id") is not { } tierId || tierId == "default") continue;
                var choice = Choice(tierId, tier.Text("name") ?? tierId, tier.Text("description"));
                if (tierId is "fast" or "priority") choice["speed"] = "fast";
                if (tierId == "ultrafast") choice["speed"] = "ultrafast";
                tiers.Add(choice);
            }
            if (tiers.Count > 1) options.Add(Select("serviceTier", "Service Tier", tiers, row.Text("defaultServiceTier") ?? "default", "speed"));
            var cache = cached.Rows("models").FirstOrDefault(m => m.Text("slug") == id);
            var windows = new JsonArray();
            foreach (var tokens in new[] { cache.Number("context_window"), cache.Number("max_context_window") }.OfType<long>().Distinct().Order())
            {
                var label = tokens >= 1000000 && tokens % 1000000 == 0 ? $"{tokens / 1000000}M" : $"{tokens / 1000}k";
                windows.Add(Choice(label.ToLowerInvariant(), label));
            }
            options.Add(Select("contextWindow", "Context Window", windows, windows.FirstOrDefault().Text("value"), "context_window"));
            models.Add(ModelSpec(id, row.Trimmed("displayName"), row.Flag("isDefault"), options));
        }
        return models;
    }

    internal static long? SelectedWindow(JsonArray? options)
    {
        var option = options?.OfType<JsonObject>().LastOrDefault(option => option.Text("id") == "contextWindow");
        return option.Number("value") ?? Window(option.Text("value"));
    }

    internal static long? Window(string? selection)
    {
        string? value = selection?.Trim().ToLowerInvariant();
        if (value is null or "" or "auto") return null;
        var number = value.EndsWith('k') || value.EndsWith('m') ? value[..^1] : value;
        if (!long.TryParse(number, out long count) || count < 1) return null;
        var scale = value.EndsWith('m') ? 1000000 : value.EndsWith('k') || count < 1000 ? 1000 : 1;
        return count <= long.MaxValue / scale ? count * scale : null;
    }

    internal static JsonObject Permission(string value, bool turn)
    {
        var args = new JsonObject { ["approvalPolicy"] = value == "full_access" ? "never" : "on-request",
            ["approvalsReviewer"] = value == "auto_review" ? "auto_review" : "user" };
        if (value.StartsWith("profile:", StringComparison.Ordinal) && value.Length > 8)
        {
            args["permissions"] = value[8..];
            return args;
        }
        var sandbox = value switch
        {
            "ask" or "auto_review" => "workspace-write", "read_only" => "read-only", "full_access" => "danger-full-access",
            _ => throw new ProtocolException("invalid_permission", $"Unknown Codex permission {value}.")
        };
        if (!turn) args["sandbox"] = sandbox;
        else args["sandboxPolicy"] = sandbox switch
        {
            "read-only" => new JsonObject { ["type"] = "readOnly", ["networkAccess"] = false },
            "workspace-write" => new JsonObject
            {
                ["type"] = "workspaceWrite", ["writableRoots"] = new JsonArray(), ["networkAccess"] = false,
                ["excludeTmpdirEnvVar"] = false, ["excludeSlashTmp"] = false
            },
            _ => new JsonObject { ["type"] = "dangerFullAccess" }
        };
        return args;
    }

    internal static string EffectivePermission(JsonObject response)
    {
        if (response.Object("activePermissionProfile").Text("id") is { } name && !name.StartsWith(':')) return "profile:" + name;
        var policy = response.Object("sandboxPolicy") ?? response.Object("sandbox");
        return (policy.Text("type"), response.Text("approvalPolicy"), response.Text("approvalsReviewer") ?? "user") switch
        {
            ("workspaceWrite", "on-request", "user") => "ask",
            ("workspaceWrite", "on-request", "auto_review" or "guardian_subagent") => "auto_review",
            ("readOnly", "on-request", "user") => "read_only",
            ("dangerFullAccess", "never", "user") => "full_access",
            _ => "effective:" + new JsonObject
            {
                ["sandbox"] = policy?.DeepClone(), ["approvalPolicy"] = response["approvalPolicy"]?.DeepClone(),
                ["approvalsReviewer"] = response.Text("approvalsReviewer"), ["activePermissionProfile"] = response["activePermissionProfile"]?.DeepClone()
            }.ToJsonString()
        };
    }

    internal static JsonObject Permissions(JsonArray profiles, string effective)
    {
        var descriptor = ProviderCapabilities.Permission("codex")!;
        var options = descriptor["options"]!.AsArray();
        foreach (var profile in profiles.OfType<JsonObject>())
        {
            if (profile.Trimmed("id") is not { } id) continue;
            var values = id switch
            {
                ":workspace" => new[] { "ask", "auto_review" },
                ":read-only" => ["read_only"], ":danger-full-access" => ["full_access"], _ => ["profile:" + id]
            };
            if (!id.StartsWith(':') && !options.Any(choice => choice.Text("value") == values[0]))
            {
                var option = Choice(values[0], id, profile.Text("description"));
                option["approval"] = "unrestricted";
                options.Add(option);
            }
            if (!profile.Flag("allowed", true))
                foreach (var option in options.OfType<JsonObject>().Where(option => values.Contains(option.Text("value"))))
                    option["unavailable"] = "Not allowed by your configuration";
        }
        if (!options.Any(choice => choice.Text("value") == effective))
        {
            var current = Choice(effective, "Current configuration");
            current["unavailable"] = "Active Codex settings";
            options.Add(current);
        }
        return descriptor;
    }
}

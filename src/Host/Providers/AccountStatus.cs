using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal static class AccountStatus
{
    internal static JsonObject Empty() => new()
    {
        ["checked_at"] = null, ["installed"] = false, ["version"] = null, ["status"] = null,
        ["auth"] = null, ["diagnostic"] = null, ["message"] = null, ["checking"] = false, ["login"] = null, ["binary"] = null
    };

    internal static JsonObject Failure(string? binary, string? message)
    {
        var value = Empty();
        value["checked_at"] = NowSeconds;
        value["installed"] = binary is not null;
        value["status"] = "Error";
        value["diagnostic"] = binary is null ? "MissingCli" : "FailedCli";
        value["message"] = message;
        value["binary"] = binary;
        return value;
    }

    internal static JsonObject Probed(HarnessProfile profile, string binary, string version, JsonObject? auth)
    {
        var installed = HarnessVersion.Parse(version);
        var result = Empty();
        result["checked_at"] = NowSeconds;
        result["installed"] = true;
        result["binary"] = binary;
        result["version"] = installed?.ToString() ?? version;
        if (installed is not null && HarnessVersion.Parse(profile.Harness.MinimumVersion) is { } minimum && installed < minimum)
            result["supported_from"] = minimum.ToString();
        bool missing = auth.Text("status") == "Unauthenticated";
        result["status"] = auth is null ? "Warning" : missing ? "Error" : "Ready";
        result["auth"] = auth?.Copy() ?? new JsonObject { ["status"] = "Unknown", ["label"] = null, ["email"] = null };
        result["diagnostic"] = auth is null ? "IndeterminateAuth" :
            missing ? profile.Endpoint ? "MissingApiKey" : "Unauthenticated" : null;
        return result;
    }

    internal static JsonObject Summary(bool signedIn, string? label = null, string? email = null)
        => new() { ["status"] = signedIn ? "Authenticated" : "Unauthenticated", ["label"] = label, ["email"] = email };

    internal static async Task<string?> ClaudePlanAsync(HarnessCommand command, CancellationToken cancel)
    {
        var home = command.Variable("CLAUDE_CONFIG_DIR");
        if (string.IsNullOrEmpty(home)) home = command.Variable(OperatingSystem.IsWindows() ? "USERPROFILE" : "HOME");
        if (string.IsNullOrEmpty(home)) return null;
        var state = await ReadAsync(Path.Combine(Path.GetFullPath(home, command.Cwd), ".claude.json"), cancel);
        return state.Object("oauthAccount").Trimmed("planDisplayName");
    }

    internal static async Task<JsonObject?> ReadAsync(string path, CancellationToken cancel)
    {
        try { return ParseObject(await File.ReadAllTextAsync(path, cancel)); }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException) { return null; }
    }

    internal static JsonObject? Claude(JsonObject? status, string? plan)
    {
        if (status is null) return null;
        if (!status.Flag("loggedIn")) return Summary(false);
        plan ??= status.Text("subscriptionType")?.ToLowerInvariant() switch
        {
            "max" => "Max", "pro" => "Pro", "team" => "Team", "enterprise" => "Enterprise", _ => null
        };
        string? label = status.Text("authMethod") is "api_key" or "api_key_helper" ? "Claude API Key" :
            plan is null ? null : $"Claude {plan} Subscription";
        return Summary(true, label, status.Trimmed("email"));
    }

    internal static JsonObject? Codex(JsonObject response)
    {
        if (!response.ContainsKey("account")) return null;
        if (response.Object("account") is not { } account) return Summary(false);
        if (account.Text("type") is "apiKey" or "apikey") return Summary(true, "OpenAI API Key");
        var name = account.Trimmed("planType")?.ToLowerInvariant().Replace('-', '_').Replace(' ', '_') switch
        {
            "free" => "Free", "go" => "Go", "plus" => "Plus", "pro" => "Pro", "pro_5x" or "pro5x" => "Pro 5x",
            "pro_20x" or "pro20x" => "Pro 20x", "team" => "Team", "business" => "Business",
            "enterprise" => "Enterprise", "edu" => "Edu", _ => null
        };
        return Summary(true, name is null ? "ChatGPT Subscription" : $"ChatGPT {name} Subscription", account.Trimmed("email"));
    }

    internal static JsonObject? Pi(JsonObject? config)
        => Providers((config ?? new()).Where(pair => pair.Value.Trimmed("type") is not null).Select(pair => pair.Key));

    internal static JsonObject? OpenCode(string text)
    {
        try
        {
            var data = JsonNode.Parse(text) as JsonArray;
            return data is null ? null : Providers(data.Where(row => row?["connections"] is JsonArray { Count: > 0 })
                .Select(row => row.Trimmed("id")).OfType<string>());
        }
        catch (JsonException) { return null; }
    }

    private static JsonObject? Providers(IEnumerable<string> values)
    {
        var names = values.Order(StringComparer.Ordinal).ToArray();
        return names.Length == 0 ? null :
            Summary(true, string.Join(", ", names.Take(3)) + (names.Length > 3 ? $" +{names.Length - 3}" : ""));
    }

    internal static JsonObject? Cursor(JsonObject? row, bool key)
        => row.Flag("isAuthenticated") ? Summary(true, email: row.Object("userInfo").Trimmed("email")) :
            !key && row.Text("status") == "unauthenticated" ? Summary(false) : null;

    internal static JsonObject? Grok(string text) => text.Split('\n', 2)[0].Trim() switch
    {
        "You are not authenticated." => Summary(false),
        "You are using XAI_API_KEY." => Summary(true, "xAI API Key"),
        _ => null
    };
}

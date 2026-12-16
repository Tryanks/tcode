using System.Globalization;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal static class AccountUsage
{
    internal static JsonObject Parse(string kind, JsonObject payload) => kind switch
    {
        "claude_code" => Claude(payload),
        "codex" => Codex(payload),
        "antigravity" => Antigravity(payload),
        _ => throw new NotSupportedException("This provider does not expose account usage.")
    };

    internal static JsonObject Combine(JsonObject next, JsonObject? last)
    {
        if (next.Text("error") is not null && !next.Rows("windows").Any() && last?.Rows("windows").Any() == true)
        {
            next["windows"] = last["windows"]?.DeepClone();
            next["fetched_at"] = last.Number("fetched_at");
            next["plan"] ??= last.Text("plan");
        }
        return next;
    }

    internal static JsonObject Failed(string message) => Summary(null, [], message);

    private static JsonObject Summary(string? plan, IEnumerable<JsonObject> windows, string? error = null)
        => new() { ["fetched_at"] = NowSeconds, ["plan"] = plan, ["windows"] = windows.Copies(), ["error"] = error };

    private static JsonObject Window(JsonNode kind, double percent, long? resets, string? scope = null)
        => new() { ["kind"] = kind, ["used_percent"] = percent, ["scope"] = scope, ["resets_at"] = resets };

    private static long? Seconds(string? time)
        => DateTimeOffset.TryParse(time, CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var parsed) &&
            parsed.ToUnixTimeSeconds() is var seconds && seconds >= 0 ? seconds : null;

    private static double? Ratio(JsonObject row, string key)
    {
        if (row[key] is not JsonValue amount) return null;
        if (amount.TryGetValue<double>(out var number)) return double.IsFinite(number) ? number : null;
        return row.Number(key);
    }

    private static int Order(JsonObject entry) => entry.Text("kind") switch
    {
        "five_hour" => 0, "weekly" when entry.Text("scope") is null => 1, "weekly" => 2, _ => 3
    };

    private static JsonObject Codex(JsonObject data)
    {
        if (data.Object("rateLimits") is not { } limits) return Failed("no rate limits reported");
        var windows = new List<JsonObject>();
        foreach (var key in new[] { "primary", "secondary" })
        {
            if (limits.Object(key) is not { } row || row.Number("windowDurationMins") is not { } minutes ||
                minutes is < 0 or > uint.MaxValue || Ratio(row, "usedPercent") is not { } percent) continue;
            JsonNode kind = minutes switch
            {
                300 => "five_hour", 10080 => "weekly",
                _ => new JsonObject { ["other"] = new JsonObject { ["minutes"] = minutes } }
            };
            windows.Add(Window(kind, percent, row.Number("resetsAt")));
        }
        return Summary(limits.Text("planType"), windows.OrderBy(Order));
    }

    private static JsonObject Claude(JsonObject data)
    {
        var plan = data.Text("subscription_type");
        if (!data.Flag("rate_limits_available", true) || data.Object("rate_limits") is not { } limits)
            return Summary(plan, [], "usage not available");
        var windows = new List<JsonObject>();
        void Add(JsonObject? row, string kind, string? scope = null)
        {
            if (row is not null && (Ratio(row, "percent") ?? Ratio(row, "utilization")) is { } percent)
                windows.Add(Window(kind, percent, Seconds(row.Text("resets_at")), scope));
        }
        if (limits["limits"] is JsonArray)
        {
            foreach (var row in limits.Rows("limits"))
            {
                var scope = row.Object("scope").Object("model").Text("display_name");
                if (row.Text("kind") == "session") Add(row, "five_hour", scope);
                else if (row.Text("group") == "weekly") Add(row, "weekly", scope);
            }
        }
        else
        {
            Add(limits.Object("five_hour"), "five_hour");
            Add(limits.Object("seven_day"), "weekly");
            Add(limits.Object("seven_day_opus"), "weekly", "Opus");
            Add(limits.Object("seven_day_sonnet"), "weekly", "Sonnet");
        }
        return Summary(plan, windows.OrderBy(Order));
    }

    private static JsonObject Antigravity(JsonObject data)
    {
        if (data.Text("status") != "SUCCESS") return Failed(data.Trimmed("error") ?? "usage not available");
        var result = data.Object("command").Object("data");
        if (result?["groups"] is not JsonArray) return Failed("usage not available");
        var windows = new List<JsonObject>();
        foreach (var group in result.Rows("groups"))
        {
            var local = new List<JsonObject>();
            foreach (var bucket in group.Rows("buckets"))
            {
                var kind = bucket.Text("window") switch { "5h" => "five_hour", "weekly" => "weekly", _ => null };
                if (kind is null || Ratio(bucket, "remaining_fraction") is not { } remaining) continue;
                local.Add(Window(kind, Math.Clamp((1 - remaining) * 100, 0, 100),
                    Seconds(bucket.Text("reset_time")), group.Trimmed("name")));
            }
            windows.AddRange(local.OrderBy(Order));
        }
        return windows.Count == 0 ? Failed("no usage windows reported") : Summary(null, windows);
    }
}

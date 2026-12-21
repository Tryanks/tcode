using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed class CodexModels
{
    private readonly Dictionary<string, (string Default, HashSet<string> Supported)> efforts = [];
    internal JsonArray Visible { get; } = [];
    internal string? Default { get; }

    internal static async Task<CodexModels> ReadAsync(JsonPipe pipe, string home, CancellationToken cancel)
    {
        var entries = await CodexApi.PagesAsync(pipe, "model/list", new JsonObject { ["includeHidden"] = true }, cancel);
        var path = Path.Combine(home, "models_cache.json");
        JsonObject? cached = null;
        try { if (File.Exists(path)) cached = ParseObject(await File.ReadAllTextAsync(path, cancel)); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Console.Error.WriteLine(e.Message); }
        return new(entries, cached);
    }

    internal CodexModels(JsonArray entries, JsonObject? cached)
    {
        foreach (var row in entries.OfType<JsonObject>())
        {
            if ((row.Trimmed("model") ?? row.Trimmed("id")) is not { } id) continue;
            if (row.Flag("isDefault")) Default = id;
            var levels = new JsonArray();
            foreach (var effort in row.Rows("supportedReasoningEfforts"))
            {
                if (effort.Trimmed("reasoningEffort") is not { } value) continue;
                var label = value switch
                {
                    "xhigh" => "Extra High",
                    "none" or "minimal" or "low" or "medium" or "high" or "max" or "ultra" =>
                        char.ToUpperInvariant(value[0]) + value[1..],
                    _ => value
                };
                levels.Add(Choice(value, label, effort.Trimmed("description")));
            }
            var initial = row.Text("defaultReasoningEffort");
            if (initial is not null) efforts[id] = (initial, levels.OfType<JsonObject>().Select(level => level.Required("value")).ToHashSet());
            if (row.Flag("hidden")) continue;
            var options = new JsonArray();
            if (levels.Count > 0) options.Add(Select("reasoningEffort", "Reasoning", levels, initial, "effort"));
            var tiers = new JsonArray(Choice("default", "Standard"));
            foreach (var tier in row.Rows("serviceTiers"))
            {
                if (tier.Trimmed("id") is not { } tierId || tierId == "default") continue;
                var name = tier.Trimmed("name") ?? tierId;
                var choice = Choice(tierId, name, tier.Trimmed("description"));
                if (tierId is "fast" or "priority" || name.Equals("fast", StringComparison.OrdinalIgnoreCase)) choice["speed"] = "fast";
                else if (tierId == "ultrafast" || name.Equals("ultrafast", StringComparison.OrdinalIgnoreCase)) choice["speed"] = "ultrafast";
                tiers.Add(choice);
            }
            if (tiers.Count > 1)
            {
                var tierId = row.Text("defaultServiceTier");
                options.Add(Select("serviceTier", "Service Tier", tiers,
                    tiers.Any(tier => tier.Text("value") == tierId) ? tierId : "default", "speed"));
            }
            var cache = cached.Rows("models").FirstOrDefault(m => m.Text("slug") == id);
            var windows = new JsonArray();
            if (cache.Number("context_window") is { } native && native > 0)
            {
                windows.Add(Preset(native));
                if (cache.Number("max_context_window") is { } maximum && maximum > native) windows.Add(Preset(maximum));
            }
            options.Add(Select("contextWindow", "Context Window", windows, windows.FirstOrDefault().Text("value"), "context_window"));
            Visible.Add(ModelSpec(id, DisplayName(row.Trimmed("displayName") ?? id), row.Flag("isDefault"), options));
        }
    }

    internal string Effort(string? model, string? chosen)
    {
        if (model is not null && efforts.TryGetValue(model, out var available))
            return chosen is not null && available.Supported.Contains(chosen) ? chosen : available.Default;
        return chosen ?? (Default is not null && efforts.TryGetValue(Default, out var current) ? current.Default : "medium");
    }

    private static JsonObject Preset(long tokens)
    {
        var label = tokens >= 1000000 && tokens % 1000000 == 0 ? $"{tokens / 1000000}M" : $"{tokens / 1000}k";
        return Choice(label.ToLowerInvariant(), label);
    }

    private static string DisplayName(string raw)
    {
        var name = raw.ToCharArray();
        if (raw.StartsWith("gpt", StringComparison.OrdinalIgnoreCase)) "GPT".CopyTo(0, name, 0, 3);
        for (int i = 1; i < name.Length; i++)
            if (name[i - 1] == '-' && char.IsAsciiLetterLower(name[i])) name[i] = char.ToUpperInvariant(name[i]);
        return new string(name);
    }
}

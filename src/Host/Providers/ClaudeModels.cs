using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal static partial class HarnessVersion
{
    [GeneratedRegex(@"(?<![0-9])([0-9]+\.[0-9]+(?:\.[0-9]+)?)(?![0-9])", RegexOptions.CultureInvariant)]
    private static partial Regex Semver();

    internal static Version? Parse(string? text)
        => Version.TryParse(Semver().Match(text ?? "").Groups[1].Value, out var version)
            ? version.Build < 0 ? new Version(version.Major, version.Minor, 0) : version : null;
}

internal sealed class ClaudeModels
{
    private readonly Dictionary<string, (JsonObject Model, JsonObject Adapter, JsonObject? Limits)> entries = [];
    private readonly Dictionary<string, string> aliases = new(StringComparer.OrdinalIgnoreCase);
    internal static readonly ClaudeModels Bundled = ReadBundled();

    private static ClaudeModels ReadBundled()
    {
        using var stream = typeof(ClaudeModels).Assembly.GetManifestResourceStream("Tcode.Host.ClaudeModels.json")
            ?? throw new InvalidDataException("Bundled Claude model catalog is missing.");
        return new ClaudeModels(JsonNode.Parse(stream)!.AsObject());
    }

    private ClaudeModels(JsonObject manifest)
    {
        if (manifest.Number("version") != 1 || manifest.Object("providers").Object("claudeAgent") is not { } family)
            throw new InvalidDataException("Unsupported Claude model manifest.");
        foreach (var row in family.Rows("models"))
        {
            if (row.Trimmed("slug") is not { } slug || row.Trimmed("name") is not { } label) continue;
            var profile = family.Object("profiles").Object(row.Text("profile") ?? "");
            if (profile is null && row.Text("profile") is not null) continue;
            var adapter = profile.Object("adapter").Object("claudeCode") ?? new JsonObject();
            var options = new JsonArray();
            foreach (var descriptor in profile.Object("capabilities").Rows("optionDescriptors"))
            {
                if (descriptor.Trimmed("id") is not { } id || descriptor.Trimmed("label") is not { } title) continue;
                var role = id switch
                {
                    "effort" => "effort", "contextWindow" => "context_window", "fastMode" => "speed", "thinking" => "thinking", _ => "model"
                };
                if (id == "effort") id = "reasoningEffort";
                if (descriptor.Text("type") == "boolean")
                {
                    options.Add(new JsonObject
                    {
                        ["id"] = id, ["kind"] = "boolean", ["label"] = title, ["default_value"] = false, ["role"] = role, ["apply"] = "live"
                    });
                    continue;
                }
                if (descriptor.Text("type") != "select") continue;
                var choices = new JsonArray();
                string? initial = null;
                foreach (var entry in descriptor.Rows("options"))
                {
                    if (entry.Trimmed("id") is not { } value || descriptor.Strings("promptInjectedValues").Contains(value)) continue;
                    choices.Add(Choice(value, entry.Text("label") ?? value, entry.Text("description")));
                    if (entry.Flag("isDefault")) initial ??= value;
                }
                options.Add(Select(id, title, choices, initial, role));
            }
            if (adapter.Number("fixedContextWindowTokens") is { } fixedWindow && !options.Any(option => option.Text("id") == "contextWindow"))
            {
                var text = fixedWindow % 1000000 == 0 ? $"{fixedWindow / 1000000}M" : $"{fixedWindow / 1000}k";
                options.Add(Select("contextWindow", "Context Window", new JsonArray(Choice(text.ToLowerInvariant(), text)), text.ToLowerInvariant(), "context_window"));
            }
            if (options.FirstOrDefault(row => row.Text("id") == "contextWindow") is JsonObject window)
            {
                window["minimum"] = 100000;
                long? largest = adapter.Number("fixedContextWindowTokens") ??
                    adapter.Object("contextWindowTokens")?.Select(pair => (long?)pair.Value).Max();
                if (largest is not null && CodexApi.Window(window.Text("default_value")) == largest)
                {
                    window["options"]!.AsArray().Insert(0, Choice("auto", "Auto", "Claude Code's own window: its auto setting, or the size /autocompact saved"));
                    window["default_value"] = "auto";
                }
            }
            entries[slug] = (ModelSpec(slug, label, family.Object("defaults").Text("chat") == slug, options),
                adapter, row.Object("adapter").Object("claudeCode"));
            foreach (var alias in row.Strings("aliases")) aliases.TryAdd(alias, slug);
        }
        if (entries.Count == 0) throw new InvalidDataException("Claude's model catalog is empty.");
    }

    internal JsonArray List(Version? installed)
        => entries.Values.Where(entry => installed is null ||
            (HarnessVersion.Parse(entry.Limits.Text("minVersion")) is not { } min || installed >= min) &&
            (HarnessVersion.Parse(entry.Limits.Text("maxVersionExclusive")) is not { } max || installed < max))
            .Select(entry => entry.Model).Copies();

    internal (string? Id, string? Effort, JsonObject Flags) Resolve(string? name, JsonArray options)
    {
        var flags = new JsonObject();
        string? effort = options.Selected("reasoningEffort");
        var normalized = name?.Split('[')[0];
        if (normalized is null || !entries.TryGetValue(aliases.GetValueOrDefault(normalized, normalized), out var entry))
            return (name, effort, flags);
        var id = entry.Model.Required("id");
        var available = entry.Model.Rows("options");
        var reasoning = available.FirstOrDefault(row => row.Text("id") == "reasoningEffort");
        if (reasoning is not null && !reasoning.Rows("options").Any(v => v.Text("value") == effort)) effort = reasoning.Text("default_value");
        if (effort == "ultracode") flags["ultracode"] = true;
        if (effort is not null && entry.Adapter.Object("effortMap") is { } map && map.ContainsKey(effort)) effort = map.Text(effort);
        foreach (var field in new[] { "fastMode", "thinking" })
            if (available.Any(option => option.Text("id") == field) &&
                options.OfType<JsonObject>().FirstOrDefault(option => option.Text("id") == field) is { } selection)
                flags[field == "thinking" ? "alwaysThinkingEnabled" : field] = selection.Flag("value");
        var selected = CodexApi.SelectedWindow(options);
        var native = available.FirstOrDefault(row => row.Text("id") == "contextWindow").Text("default_value");
        var window = selected ?? CodexApi.Window(native);
        if (window is not null && window >= 100000)
        {
            var tokens = entry.Adapter.Object("contextWindowTokens");
            if (tokens is not null && window > CodexApi.Window(native))
            {
                var key = tokens.Where(pair => (long?)pair.Value >= window).OrderBy(pair => (long?)pair.Value).FirstOrDefault().Key;
                if (key is not null) id += entry.Adapter.Object("modelSuffixes").Object("contextWindow").Text(key);
            }
            if (selected is not null || tokens?.Any(pair => (long?)pair.Value > window) == true)
                flags["autoCompactWindow"] = window;
        }
        return (id, effort, flags);
    }

    internal static async Task<ClaudeModels> LoadAsync(string data, HttpClient client, bool network, Action<string> report, CancellationToken cancel)
    {
        var path = Path.Combine(data, "claude-model-manifest.json");
        var models = Bundled;
        if (File.Exists(path))
        {
            try
            {
                var cache = ParseObject(await File.ReadAllTextAsync(path, cancel));
                if (cache.Object("manifest") is { } saved)
                {
                    models = new ClaudeModels(saved);
                    if (Wire.Now - cache.Number("fetchedAtMs") < 3600000) return models;
                }
            }
            catch (Exception e) when (e is IOException or InvalidDataException or UnauthorizedAccessException) { report(e.Message); }
        }
        if (!network) return models;
        foreach (var source in new[]
        {
            "https://raw.githubusercontent.com/pingdotgg/t3code/main/apps/server/src/provider/model-manifest.json",
            "https://raw.githubusercontent.com/Tryanks/tcode/main/crates/agent/src/claude_model_manifest.json"
        })
        {
            try
            {
                using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel);
                timeout.CancelAfter(TimeSpan.FromSeconds(10));
                var text = await client.GetStringAsync(source, timeout.Token);
                if (text.Length > 1024 * 1024 || ParseObject(text) is not { } manifest) throw new InvalidDataException("Invalid Claude model manifest.");
                models = new ClaudeModels(manifest);
                var next = new JsonObject { ["fetchedAtMs"] = Wire.Now, ["manifest"] = manifest };
                await PrivateFile.WriteAsync(path, next.ToJsonString(), cancel);
                break;
            }
            catch (Exception e) when (!cancel.IsCancellationRequested) { report(e.Message); }
        }
        return models;
    }
}

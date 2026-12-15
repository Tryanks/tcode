using System.Globalization;
using System.Net;
using System.Net.Http.Headers;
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
    private readonly Dictionary<string, (JsonObject Model, JsonObject Adapter, Version? Min, Version? Max)> entries = [];
    private readonly Dictionary<string, string> aliases = new(StringComparer.OrdinalIgnoreCase);
    private readonly DateTimeOffset updated;
    private readonly List<string> issues = [];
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
        if (manifest.Text("updatedAt") is { } date && !DateTimeOffset.TryParse(date, CultureInfo.InvariantCulture,
                DateTimeStyles.AssumeUniversal, out updated))
            throw new InvalidDataException("Invalid Claude model manifest date.");
        foreach (var row in family.Rows("models"))
        {
            if (row.Trimmed("slug") is not { } slug || row.Trimmed("name") is not { } label)
            { issues.Add("Skipped a Claude model with no ID or name."); continue; }
            if (entries.ContainsKey(slug))
            { issues.Add($"Skipped a duplicate Claude model '{slug}'."); continue; }
            var profile = family.Object("profiles").Object(row.Text("profile") ?? "");
            if (profile is null && row.Text("profile") is not null)
            { issues.Add($"Skipped '{slug}' because its model profile is missing."); continue; }
            var limits = row.Object("adapter").Object("claudeCode");
            var min = HarnessVersion.Parse(limits.Text("minVersion"));
            var max = HarnessVersion.Parse(limits.Text("maxVersionExclusive"));
            if (min is null && limits?["minVersion"] is not null || max is null && limits?["maxVersionExclusive"] is not null ||
                min is not null && max is not null && min >= max)
            { issues.Add($"Skipped '{slug}' because its Claude Code version range is invalid."); continue; }
            var adapter = profile.Object("adapter").Object("claudeCode") ?? new JsonObject();
            if (adapter.Object("contextWindowTokens") is { } sizes && sizes.Any(pair => sizes.Number(pair.Key) is not > 0))
            { issues.Add($"Skipped '{slug}' because its context window sizes are invalid."); continue; }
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
                if (choices.Count > 0) options.Add(Select(id, title, choices, initial, role));
            }
            if (adapter.Number("fixedContextWindowTokens") is { } fixedWindow && !options.Any(option => option.Text("id") == "contextWindow"))
            {
                var text = fixedWindow % 1000000 == 0 ? $"{fixedWindow / 1000000}M" : $"{fixedWindow / 1000}k";
                options.Add(Select("contextWindow", "Context Window", new JsonArray(Choice(text.ToLowerInvariant(), text)), text.ToLowerInvariant(), "context_window"));
            }
            if (options.FirstOrDefault(row => row.Text("id") == "contextWindow") is JsonObject window && window["options"] is JsonArray sizesList)
            {
                window["minimum"] = 100000;
                long? largest = adapter.Number("fixedContextWindowTokens") ??
                    adapter.Object("contextWindowTokens")?.Select(pair => (long?)pair.Value).Max();
                if (largest is not null && CodexApi.Window(window.Text("default_value")) == largest)
                {
                    sizesList.Insert(0, Choice("auto", "Auto", "Claude Code's own window: its auto setting, or the size /autocompact saved"));
                    window["default_value"] = "auto";
                }
            }
            entries[slug] = (ModelSpec(slug, label, family.Object("defaults").Text("chat") == slug, options),
                adapter, min, max);
            foreach (var alias in row.Strings("aliases")) aliases.TryAdd(alias, slug);
        }
        if (entries.Count == 0) throw new InvalidDataException("Claude's model catalog is empty.");
    }

    internal JsonArray List(Version? installed)
        => entries.Values.Where(entry => installed is null ||
            (entry.Min is null || installed >= entry.Min) && (entry.Max is null || installed < entry.Max))
            .Select(entry => entry.Model).Copies();

    internal (string? Id, string? Effort, JsonObject Flags) Resolve(string? name, JsonArray options)
    {
        var flags = new JsonObject();
        string? effort = options.Selected("reasoningEffort");
        var normalized = name?.Trim().Split('[')[0];
        if (normalized is null || !entries.TryGetValue(normalized, out var entry) &&
            (!aliases.TryGetValue(normalized, out var slug) || !entries.TryGetValue(slug, out entry)))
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
        if (window >= 100000 && (entry.Adapter.Number("fixedContextWindowTokens") is not null ||
                entry.Adapter.Object("contextWindowTokens") is { Count: > 0 }))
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

    private const string Primary = "https://raw.githubusercontent.com/pingdotgg/t3code/main/apps/server/src/provider/model-manifest.json";
    private const string Mirror = "https://raw.githubusercontent.com/Tryanks/tcode/main/src/Host/Providers/ClaudeModels.json";
    private const string LegacyMirror = "https://raw.githubusercontent.com/Tryanks/tcode/main/crates/agent/src/claude_model_manifest.json";

    internal static async Task<ClaudeModels> LoadAsync(string data, HttpClient client, bool network, Action<string> report, CancellationToken cancel)
    {
        var path = Path.Combine(data, "claude-model-manifest.json");
        var models = Bundled;
        JsonObject? cache = null;
        if (File.Exists(path))
        {
            try
            {
                var saved = ParseObject(await File.ReadAllTextAsync(path, cancel));
                if (saved.Object("manifest") is not { } manifest) throw new InvalidDataException("Invalid cached Claude model manifest.");
                var candidate = new ClaudeModels(manifest);
                if (candidate.updated >= models.updated)
                {
                    cache = saved;
                    models = candidate;
                }
            }
            catch (Exception e) when (e is IOException or InvalidDataException or UnauthorizedAccessException) { report(e.Message); }
        }
        if (network && (cache.Number("fetchedAtMs") is not { } fetched || Wire.Now - fetched is < 0 or >= 3600000))
        {
            var refreshed = false;
            var sources = new Queue<string>([Primary, Mirror]);
            while (sources.TryDequeue(out var source))
            {
                try
                {
                    using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel);
                    timeout.CancelAfter(TimeSpan.FromSeconds(10));
                    using var request = new HttpRequestMessage(HttpMethod.Get, source);
                    if (cache.Text("source") == source && EntityTagHeaderValue.TryParse(cache.Text("etag"), out var tag))
                        request.Headers.IfNoneMatch.Add(tag);
                    using var response = await client.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, timeout.Token);
                    if (source == Mirror && response.StatusCode == HttpStatusCode.NotFound)
                    { sources.Enqueue(LegacyMirror); continue; }
                    if (response.StatusCode == HttpStatusCode.NotModified && request.Headers.IfNoneMatch.Count > 0)
                    { refreshed = true; continue; }
                    response.EnsureSuccessStatusCode();
                    await response.Content.LoadIntoBufferAsync(1024 * 1024, timeout.Token);
                    var manifest = ParseObject(await response.Content.ReadAsStringAsync(timeout.Token))
                        ?? throw new InvalidDataException("Invalid Claude model manifest.");
                    var candidate = new ClaudeModels(manifest);
                    if (candidate.updated < models.updated) continue;
                    models = candidate;
                    refreshed = true;
                    cache = new JsonObject { ["source"] = source, ["etag"] = response.Headers.ETag?.ToString(), ["manifest"] = manifest };
                }
                catch (Exception e) when (!cancel.IsCancellationRequested) { report(e.Message); }
            }
            if (refreshed && cache is not null)
            {
                cache["fetchedAtMs"] = Wire.Now;
                try { await PrivateFile.WriteAsync(path, cache.ToJsonString(), cancel); }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException) { report(e.Message); }
            }
        }
        foreach (var issue in models.issues) report(issue);
        return models;
    }
}

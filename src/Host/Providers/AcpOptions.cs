using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed class AcpOptions(string provider)
{
    internal const string ModelId = "acp:model";
    internal string ModeId => provider == "antigravity" ? "mode" : "acp:mode";
    internal sealed record Setting(JsonObject Descriptor, string? ConfigId, JsonNode Value);
    private readonly Dictionary<string, Setting> settings = [];
    private readonly JsonObject? permissions = ProviderCapabilities.Permission(provider);
    private bool fullAccess;
    internal string? Model => settings.GetValueOrDefault(ModelId)?.Value.ToString();
    internal Setting? Get(string key) => settings.GetValueOrDefault(key);
    internal JsonArray Descriptors => settings.Values.Where(setting => setting.Descriptor.Text("id") != ModelId)
        .Select(setting => setting.Descriptor).Copies();
    internal JsonArray Selections => settings.Where(pair => pair.Key != ModelId).Select(pair =>
        Selection(pair.Key, pair.Value.Value)).Copies();
    internal JsonArray Models => settings.GetValueOrDefault(ModelId)?.Descriptor.Rows("options").Select(choice =>
    {
        var id = choice.Required("value");
        return ModelSpec(id, choice.Text("label"), settings[ModelId].Descriptor.Text("default_value") == id);
    }).Copies() ?? [];

    internal void OverrideMode() => fullAccess = true;

    internal void Changed(string id, JsonNode selection)
    {
        if (settings.TryGetValue(id, out var entry)) settings[id] = entry with { Value = selection.DeepClone() };
    }

    internal void Ingest(JsonObject data)
    {
        if (data.Object("modes") is { } modes && modes.Text("currentModeId") is { } mode)
        {
            var choices = modes.Rows("availableModes").Where(row => row.Text("id") is not null)
                .Select(row => Choice(row.Required("id"), row.Text("name") ?? row.Required("id"), row.Text("description"))).Copies();
            Add(ModeId, null, "Mode", mode, choices);
        }
        if (data.Object("models") is { } models && models.Text("currentModelId") is { } model)
        {
            var choices = models.Rows("availableModels").Where(row => row.Text("modelId") is not null)
                .Select(row => Choice(row.Required("modelId"), row.Text("name") ?? row.Required("modelId"), row.Text("description"))).Copies();
            Add(ModelId, null, "Model", model, choices);
        }
        if (data["configOptions"] is not JsonArray) return;
        var present = data.Rows("configOptions").Select(row => row.Text("id")).ToHashSet();
        foreach (var (key, entry) in settings.ToArray())
            if (entry.ConfigId is { } configId && !present.Contains(configId)) settings.Remove(key);
        foreach (var row in data.Rows("configOptions"))
        {
            if (row.Trimmed("id") is not { } config) continue;
            string id = row.Text("category") switch
            {
                "mode" => ModeId, "model" => ModelId, "thought_level" or "thoughtLevel" => "reasoningEffort",
                _ => "acp:cfg:" + config
            };
            var label = row.Trimmed("name") ?? config;
            if (row.Text("type") == "boolean" && row["currentValue"] is JsonValue flag && flag.TryGetValue<bool>(out var initial))
            {
                var descriptor = new JsonObject
                {
                    ["id"] = id, ["kind"] = "boolean", ["label"] = label, ["default_value"] = initial, ["role"] = Role(id), ["apply"] = "live"
                };
                settings[id] = new(descriptor, config, flag.DeepClone());
            }
            else if (row.Text("type") == "select" && row.Text("currentValue") is { } selected)
                Add(id, config, label, selected, Choices(row));
        }
    }

    private static JsonArray Choices(JsonObject row)
    {
        var options = new JsonArray();
        foreach (var option in row.Rows("options"))
        {
            if (option["options"] is not JsonArray) Append(option, null);
            else foreach (var entry in option.Rows("options")) Append(entry, option.Text("name"));
        }
        return options;

        void Append(JsonObject item, string? group)
        {
            if (item.Text("value") is not { } value) return;
            var label = item.Text("name") ?? value;
            options.Add(Choice(value, group is null ? label : $"{group} · {label}", item.Text("description")));
        }
    }

    private string Role(string id)
        => id == "reasoningEffort" ? "effort" : id == ModeId && (permissions is null || provider == "antigravity") ? "permission" : "model";

    private void Add(string id, string? configId, string label, string current, JsonArray choices)
    {
        var permission = permissions.Text("id") == id ? permissions : null;
        foreach (var entry in choices.OfType<JsonObject>())
        {
            if (id == "acp:mode") entry["approval"] = "unrestricted";
            if (permission is not null)
            {
                var match = permission.Rows("options").FirstOrDefault(c => c.Text("value") == entry.Text("value"));
                entry["approval"] = match.Text("approval") ?? "unrestricted";
                if (match.Text("apply") == "restart") entry["apply"] = "restart";
            }
        }
        foreach (var choice in permission.Rows("options").Where(c => c.Text("apply") == "restart"))
            if (!choices.Any(entry => entry.Text("value") == choice.Text("value"))) choices.Add(choice.Copy());
        var descriptor = Select(id, permission.Text("label") ?? label, choices, current, Role(id));
        if (permission is not null)
        {
            descriptor["recommended"] = permission.Text("recommended");
            descriptor["permissive"] = permission.Text("permissive");
        }
        settings[id] = new(descriptor, configId, fullAccess && id == ModeId ? "full-access" : current);
    }
}

using System.Text.Json;
using System.Text.Json.Nodes;

namespace Tcode.Host.Providers;

internal static class ProviderJson
{
    internal static string? Text(this JsonNode? node, string key)
        => node is JsonObject obj && obj[key] is JsonValue value && value.TryGetValue<string>(out var text)
            ? text : null;

    internal static string? Trimmed(this JsonNode? node, string key)
        => node.Text(key)?.Trim() is { Length: > 0 } value ? value : null;

    internal static bool Flag(this JsonNode? node, string key, bool fallback = false)
        => node is JsonObject obj && obj[key] is JsonValue value && value.TryGetValue<bool>(out var flag)
            ? flag : fallback;

    internal static long? Number(this JsonNode? node, string key)
    {
        if (node is not JsonObject obj || obj[key] is not JsonValue v) return null;
        if (v.TryGetValue<long>(out long result)) return result;
        if (v.TryGetValue<int>(out int i)) return i;
        if (v.TryGetValue<ulong>(out ulong u) && u <= long.MaxValue) return (long)u;
        return null;
    }

    internal static JsonObject? Object(this JsonNode? node, string key)
        => node is JsonObject obj ? obj[key] as JsonObject : null;

    internal static JsonObject Ensure(this JsonObject obj, string key)
    {
        if (obj[key] is JsonObject value) return value;
        if (obj[key] is not null) throw new InvalidDataException($"Invalid {key} data.");
        obj[key] = value = new JsonObject();
        return value;
    }

    internal static IEnumerable<JsonObject> Rows(this JsonNode? node, string key)
        => node is JsonObject obj && obj[key] is JsonArray array ? array.OfType<JsonObject>() : [];

    internal static IEnumerable<string> Strings(this JsonNode? node, string key)
        => node is JsonObject obj && obj[key] is JsonArray array ? array.OfType<JsonValue>()
            .Where(v => v.GetValueKind() == JsonValueKind.String).Select(v => v.GetValue<string>()) : [];

    internal static JsonArray StringArray(IEnumerable<string> values)
        => new(values.Select(value => (JsonNode?)value).ToArray());

    internal static JsonArray Copies(this IEnumerable<JsonNode> values)
        => new(values.Select(value => value.DeepClone()).ToArray());

    internal static JsonObject Copy(this JsonObject obj) => (JsonObject)obj.DeepClone();

    internal static JsonObject? ParseObject(string? text)
    {
        if (string.IsNullOrWhiteSpace(text)) return null;
        try { return JsonNode.Parse(text) as JsonObject; }
        catch (JsonException) { return null; }
    }

    internal static JsonObject Tagged(string kind, string value, JsonObject? fields = null)
    {
        var result = fields ?? new JsonObject();
        result[kind] = value;
        return result;
    }

    internal static JsonObject Choice(string id, string label, string? description = null)
        => new() { ["value"] = id, ["label"] = label, ["description"] = description };

    internal static JsonObject Select(string id, string label, JsonArray choices, string? initial,
        string role = "model", string timing = "live") => new()
    {
        ["kind"] = "select", ["id"] = id, ["label"] = label, ["options"] = choices,
        ["default_value"] = initial, ["role"] = role, ["apply"] = timing
    };

    internal static JsonObject ModelSpec(string id, string? name, bool initial, JsonArray? options = null)
        => new() { ["id"] = id, ["display_name"] = name ?? id, ["is_default"] = initial, ["options"] = options ?? new JsonArray() };

    internal static JsonObject Selection(string id, JsonNode? value) => new() { ["id"] = id, ["value"] = value?.DeepClone() };

    internal static string? Selected(this JsonArray? options, string id)
        => options?.OfType<JsonObject>().LastOrDefault(option => option.Text("id") == id).Text("value");

    internal static long NowSeconds => DateTimeOffset.UtcNow.ToUnixTimeSeconds();
}

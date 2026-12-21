using System.Globalization;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal static class ToolValues
{
    public static string? Text(JsonNode? value)
        => value is JsonValue scalar && scalar.TryGetValue<string>(out var text) ? text : null;

    public static bool Flag(JsonNode? value, bool fallback = false)
        => value is JsonValue scalar && scalar.TryGetValue<bool>(out var flag) ? flag : fallback;

    public static long Number(JsonNode? value, long fallback = 0)
        => value is JsonValue scalar && (scalar.TryGetValue<long>(out var number)
             || long.TryParse(scalar.ToString(), NumberStyles.Integer, CultureInfo.InvariantCulture, out number))
           ? number : fallback;

    public static int Integer(JsonObject args, string key, int min, int max, int? fallback = null)
    {
        var value = args[key] is null && fallback is int def ? def : Number(args[key], long.MinValue);
        if (value < min || value > max)
            throw new ProtocolException("invalid_argument", $"{key} must be an integer between {min} and {max}.");
        return (int)value;
    }

    public static IEnumerable<JsonObject> Objects(JsonNode? value) => value is JsonArray list ? list.OfType<JsonObject>() : [];

    public static IEnumerable<string> Strings(JsonNode? value)
        => value is JsonArray list ? list.Select(Text).OfType<string>() : [];

    public static JsonArray List(IEnumerable<JsonNode> items)
    {
        var rows = new JsonArray();
        foreach (var item in items) rows.Add(item.Parent is null ? item : item.DeepClone());
        return rows;
    }

    public static JsonArray TextList(IEnumerable<string> items)
    {
        var rows = new JsonArray();
        foreach (var item in items) rows.Add(item);
        return rows;
    }

    public static (string Name, JsonObject Fields) Variant(JsonNode? node)
    {
        if (Text(node) is string name) return (name, new());
        if (node is JsonObject { Count: 1 } obj && obj.First() is var pair && pair.Value is JsonObject fields)
            return (pair.Key, fields);
        throw new ProtocolException("invalid_argument", "Expected an operation name or a single operation with arguments.");
    }

    public static bool IsSettled(JsonObject meta)
        => Text(meta["settled_override"]) switch
        {
            "settled" => true,
            null => meta["settled_at"] is not null,
            _ => false
        };

    public static bool HasLead(JsonObject meta)
        => meta["remote_parent"] is not null || meta["parent_session_id"] is not null && meta["native_subagent"] is null;

    public static HostPeer CallerPeer(this HostRuntime host, SessionState session)
    {
        if (Text(session.Extras["turn_space"]) is not string space) return HostPeer.Local;
        var peer = host.Remote?.GetSpacePeer(space);
        if (peer?.SpaceId != space || peer.ViewOnly || !peer.AllowsProject(session.ProjectId))
            throw new ProtocolException("out_of_scope", "This thread's space no longer allows this action.");
        return peer;
    }
}

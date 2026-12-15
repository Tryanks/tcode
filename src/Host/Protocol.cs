using System.Text.Json.Nodes;

namespace Tcode.Host;

public static class Wire
{
    public const int Version = global::Tcode.Remote.ProtocolVersion.Current;

    public static JsonObject Tag(string type) => new() { ["type"] = type };

    public static JsonObject Tag(string type, JsonNode? content)
        => new() { ["type"] = type, ["content"] = content?.DeepClone() };

    public static JsonObject Unit() => Tag("unit");
    public static long Now => DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();

    public static string Required(this JsonObject obj, string field)
        => obj[field] is JsonValue v && v.TryGetValue<string>(out var text) && !string.IsNullOrWhiteSpace(text)
            ? text : throw new ProtocolException("decode_error", $"Missing or invalid {field}.");
}

public sealed class ProtocolException(string code, string message) : Exception(message)
{
    public string Code { get; } = code;
    public JsonObject ToJson() => new() { ["code"] = Code, ["message"] = Message };
}

public sealed record HostPeer(
    string Id,
    string? DeviceId = null,
    string? SpaceId = null,
    IReadOnlySet<string>? ProjectIds = null,
    bool ViewOnly = false,
    JsonObject? Policy = null,
    string? MachineId = null,
    string? Name = null,
    string? SpaceName = null)
{
    public static HostPeer Local { get; } = new("local");
    public bool IsLocal => DeviceId is null && MachineId is null && SpaceId is null && !ViewOnly;
    public bool Full => SpaceId is null && MachineId is null && !ViewOnly;
    public bool AllowsProject(string? projectId)
        => SpaceId is null || projectId is not null && ProjectIds?.Contains(projectId) == true;

    internal bool AllowsSession(SessionState session)
        => AllowsProject(session.ProjectId) && (SpaceId == null || session.Meta["draft_text"] == null ||
            (string?)session.Extras["draft_device_id"] == DeviceId);

    internal bool HasSameScope(HostPeer? other)
        => other != null && SpaceId == other.SpaceId && ViewOnly == other.ViewOnly && SpaceName == other.SpaceName
            && (ProjectIds == null ? other.ProjectIds == null : other.ProjectIds != null && ProjectIds.SetEquals(other.ProjectIds))
            && JsonNode.DeepEquals(Policy, other.Policy);
}

public sealed record HostCall(HostPeer Peer, string Type, JsonObject Args, CancellationToken Cancel = default,
    string? Key = null, ulong? After = null, string? KnownIndex = null)
{
    public string SessionId => Args.Required("session_id");
}

public interface IHostModule
{
    void Register(HostRuntime host);
}

public sealed class SessionState(string id)
{
    internal ProviderLaunch? ActiveLaunch { get; set; }
    public string Id { get; } = id;
    public JsonObject Meta { get; set; } = new() { ["id"] = id };
    public JsonObject Status { get; set; } = new() { ["session_id"] = id };
    public JsonObject Plan { get; set; } = new() { ["session_id"] = id, ["steps"] = new JsonArray() };
    public JsonObject Extras { get; set; } = new();
    public EventLog Records { get; } = new();
    public string? ProjectId => (string?)Meta["project_id"];
    public string Cwd => Meta.Required("cwd");
}

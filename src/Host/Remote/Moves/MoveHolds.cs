using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Host;

public sealed partial class RemoteModule
{
    private JsonObject Journals => (host.Extras["project_moves"] ??= new JsonObject()).AsObject();

    private IEnumerable<JsonObject> CurrentMoves() => host.Extras["project_moves"] is JsonObject records
        ? records.Select(e => e.Value).OfType<JsonObject>().Where(m => (string?)m["stage"]?["type"] != "aborting")
        : [];

    public bool MovingProject(string? id) => id != null && CurrentMoves().Any(m => (string?)m["project_id"] == id);

    public bool MovingThread(string id) => CurrentMoves().Any(m => RemoteProtocol.Strings(m["thread_ids"]).Contains(id)
        || host.Sessions.TryGetValue(id, out var session) && (string?)m["project_id"] == session.ProjectId);
}
